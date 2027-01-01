//! Garbage collection tests for special methods, descriptors, metaclasses, container
//! mutations, formatting, calls, and string/bytes `replace`.
//!
//! Each program runs normally and with `collect_always(true)` so values held only in Rust
//! variables are caught immediately.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use kringel::{Engine, RunError, compile};

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn run_both(name: &str, source: &str) -> String {
    let program = compile(source, name).unwrap_or_else(|e| panic!("{name}: compile failed: {e}"));
    let [normal, always] = [false, true].map(|collect_always| {
        let cap = Capture::default();
        let mut engine = Engine::builder()
            .output(cap.clone())
            .collect_always(collect_always)
            .build();
        let res = engine.run(&program);
        assert!(
            res.is_ok(),
            "{name} (collect_always={collect_always}): unexpected error: {res:?}"
        );
        String::from_utf8(cap.0.lock().unwrap().clone()).unwrap()
    });
    assert_eq!(
        normal, always,
        "{name}: output differs between normal and collect_always"
    );
    always
}

fn run_with_prelude(name: &str, body: &str) -> String {
    let source = format!("{PRELUDE}\n{body}");
    run_both(name, &source)
}

fn run_expect_error(name: &str, source: &str, expected_err: &str) {
    let program = compile(source, name).unwrap_or_else(|e| panic!("{name}: compile failed: {e}"));
    for collect_always in [false, true] {
        let mut engine = Engine::builder()
            .output(Capture::default())
            .collect_always(collect_always)
            .build();
        let Err(err) = engine.run(&program) else {
            panic!("{name} (collect_always={collect_always}): expected error");
        };
        let text = err.to_string();
        assert!(
            text.contains(expected_err),
            "{name} (collect_always={collect_always}): expected `{expected_err}`, got `{text}`"
        );
    }
}

const PRELUDE: &str = r#"
BIG = 1 << 60
def churn(n=30):
    acc = []
    for i in range(n):
        acc.append((str(BIG + i) + "_xyz", (BIG + i, BIG + i + 1)))
    return len(acc)

def fresh_big(k=0):
    return (1 << 58) + k + (1 << 57)

def fresh_str(s):
    return "".join([s[:1], s[1:]]) if s else ""

def fresh_tuple(k=0):
    return (fresh_big(k), fresh_str("tok_" + str(k)))

class CallableObj:
    def __init__(self, fn, owner=None):
        self.fn = fn
        self.owner = owner
    def __call__(self, *args, **kw):
        churn(15)
        if self.owner is None:
            return self.fn(*args, **kw)
        return self.fn(self.owner, *args, **kw)

class GetDesc:
    """Custom descriptor whose __get__ allocates garbage and returns a fresh callable."""
    def __init__(self, fn, delete_from=None, attr_name=None):
        self.fn = fn
        self.delete_from = delete_from
        self.attr_name = attr_name
    def __get__(self, obj, owner=None):
        churn(25)
        if self.delete_from is not None and self.attr_name is not None:
            cls = self.delete_from
            name = self.attr_name
            self.delete_from = None
            delattr(cls, name)
            churn(25)
        return CallableObj(self.fn, obj)

class NestedGetDesc:
    """Descriptor whose __get__ returns an object whose __call__ is ITSELF a GetDesc."""
    def __init__(self, fn):
        self.fn = fn
    def __get__(self, obj, owner=None):
        churn(20)
        fn = self.fn
        class Inner:
            __call__ = GetDesc(lambda inner_self, *a, **kw: fn(obj, *a, **kw))
        return Inner()

class BoundMethodDesc:
    """Descriptor returning a fresh bound method."""
    def __init__(self, fn):
        self.fn = fn
    def __get__(self, obj, owner=None):
        churn(20)
        fn = self.fn
        class Holder:
            def run(hself, *a, **kw):
                churn(15)
                return fn(obj, *a, **kw)
        return Holder().run
"#;

#[test]
fn special_methods_via_get_and_fresh_objects() {
    let code = format!(
        r#"{PRELUDE}
class Seq:
    def __init__(self, n):
        self.n = n
    __len__ = GetDesc(lambda self: self.n)
    __getitem__ = NestedGetDesc(lambda self, k: (
        next(iter(())) if k < (1 << 55) else (k + 1, fresh_str("item"), fresh_tuple(1))
    ))
    __setitem__ = GetDesc(lambda self, k, v: None)
    __delitem__ = GetDesc(lambda self, k: None)
    __contains__ = BoundMethodDesc(lambda self, k: k == fresh_big(3))
    __add__ = NestedGetDesc(lambda self, other: fresh_big(7) + other)
    __radd__ = GetDesc(lambda self, other: fresh_tuple(2))
    __iadd__ = BoundMethodDesc(lambda self, other: fresh_big(9))
    __eq__ = GetDesc(lambda self, other: True)
    __lt__ = NestedGetDesc(lambda self, other: True)
    __hash__ = GetDesc(lambda self: fresh_big(11))
    __repr__ = GetDesc(lambda self: fresh_str("SeqRepr_" + str(fresh_big(1))))
    __str__ = NestedGetDesc(lambda self: fresh_str("SeqStr_" + str(fresh_big(2))))
    __format__ = GetDesc(lambda self, spec: fresh_str("FMT:" + spec + ":" + str(fresh_big(3))))
    __bool__ = GetDesc(lambda self: True)
    __neg__ = GetDesc(lambda self: fresh_big(13))
    __index__ = GetDesc(lambda self: 2)
    __int__ = GetDesc(lambda self: fresh_big(14))
    __float__ = GetDesc(lambda self: 3.25)
    __round__ = GetDesc(lambda self, *a: fresh_big(15))
    __bytes__ = GetDesc(lambda self: b"abc" * 5)
    __abs__ = GetDesc(lambda self: fresh_big(16))
    __pow__ = GetDesc(lambda self, e, *m: fresh_big(17))
    __divmod__ = GetDesc(lambda self, o: (fresh_big(18), fresh_big(19)))

s = Seq((1 << 56) + 2)
r = reversed(s)
v1 = next(r)
v2 = next(r)
print(v1[0] == (1 << 56) + 2, v2[0] == (1 << 56) + 1)

# Sequence iteration with big index via __getitem__ (small index 0,1,2)
class SmallSeq:
    __getitem__ = GetDesc(lambda self, k: fresh_big(k) if k < 3 else [][0])
print(len(list(SmallSeq())))
print(fresh_big(1) in SmallSeq())
print(fresh_big(99) in SmallSeq())

# Direct special methods with unrooted fresh BigInts / strings / tuples / bound methods
print(s[fresh_big(1)][0] == fresh_big(1) + 1)
s[fresh_big(2)] = fresh_tuple(4)
del s[fresh_big(5)]
print(fresh_big(3) in s, fresh_big(4) in s)
print(s + fresh_big(1) == fresh_big(7) + fresh_big(1))
print((fresh_big(1) + s)[0] == fresh_big(2))
t = s
t += fresh_big(2)
print(t == fresh_big(9))
print(s == fresh_big(1), s < fresh_big(2))
print(hash(s) != 0)
print(repr(s).startswith("SeqRepr_"))
print(str(s).startswith("SeqStr_"))
print(f"{{s:{{fresh_str('w')}}}}".startswith("FMT:w:"))
print(bool(s), -s == fresh_big(13), int(s) == fresh_big(14), float(s) == 3.25)
print(round(s, fresh_big(1)) == fresh_big(15), abs(s) == fresh_big(16))
print(pow(s, fresh_big(1), fresh_big(2)) == fresh_big(17))
print(divmod(s, fresh_big(1))[0] == fresh_big(18))
print(bytes(s) == b"abc" * 5)
print([10, 20, 30][s] == 30)
print("abcdef"[s:fresh_big(1)] == "cdef")
print("ab" * s == "abab")
print(b"xy" * s == b"xyxy")

# Descriptor deletes itself from class while __get__ runs
class SelfDelete:
    pass
SelfDelete.__getitem__ = GetDesc(lambda self, k: k + 1, delete_from=SelfDelete, attr_name="__getitem__")
SelfDelete.__setitem__ = GetDesc(lambda self, k, v: None, delete_from=SelfDelete, attr_name="__setitem__")
SelfDelete.__delitem__ = GetDesc(lambda self, k: None, delete_from=SelfDelete, attr_name="__delitem__")
SelfDelete.__len__ = GetDesc(lambda self: 42, delete_from=SelfDelete, attr_name="__len__")
sd = SelfDelete()
print(sd[fresh_big(10)] == fresh_big(10) + 1)
sd[fresh_big(11)] = fresh_tuple(11)
del sd[fresh_big(12)]
print(len(sd))
"#
    );
    let out = run_both("special_methods_via_get_and_fresh_objects", &code);
    assert!(out.contains("True True\n3\nTrue\nFalse\n"));
    assert!(out.ends_with("42\n"));
}

const DESCRIPTORS_AND_DYNAMIC_NAMES: &str = r#"class StrSub(str):
    def __eq__(self, other):
        churn(10)
        return str.__eq__(self, other)
    def __hash__(self):
        churn(10)
        return str.__hash__(self)

class DataDesc:
    def __init__(self):
        self.val = fresh_big(1)
    def __get__(self, obj, owner=None):
        churn(20)
        if obj is None:
            return self
        return (self.val, fresh_tuple(1))
    def __set__(self, obj, value):
        churn(20)
        self.val = value
    def __delete__(self, obj):
        churn(20)
        self.val = fresh_big(99)

# Data descriptor whose __set__ and __delete__ are themselves GetDescs that delete the descriptor from the owner class!
class TrickyDesc:
    pass
TrickyDesc.__set__ = GetDesc(lambda self, obj, val: setattr(obj, "captured", val))
TrickyDesc.__delete__ = GetDesc(lambda self, obj: setattr(obj, "deleted", fresh_big(77)))
TrickyDesc.__get__ = CallableObj(lambda self, obj, owner=None: fresh_tuple(3))

class DelHostDesc:
    pass
DelHostDesc.__set__ = GetDesc(lambda self, obj, val: setattr(obj, "del_cap", val), delete_from=None, attr_name=None)

class Host:
    d = DataDesc()
    t = TrickyDesc()
    @property
    def p(self):
        churn(20)
        return fresh_big(20)
    @p.setter
    def p(self, v):
        churn(20)
        self._p = v
    @p.deleter
    def p(self):
        churn(20)
        self._p = fresh_big(21)

    # classmethod wrapping a custom descriptor
    cm = classmethod(GetDesc(lambda cls, *a: (cls.__name__, fresh_tuple(5), a)))
    # nested classmethod wrapping descriptor
    ncm = classmethod(classmethod(GetDesc(lambda cls, *a: (cls.__name__, fresh_big(22)))))

# Descriptor that deletes ITSELF from Host during __set__'s __get__!
class SelfDelAttrDesc:
    pass
SelfDelAttrDesc.__set__ = GetDesc(lambda self, obj, val: setattr(obj, "sd_val", val), delete_from=Host, attr_name="sd_attr")
SelfDelAttrDesc.__delete__ = GetDesc(lambda self, obj: setattr(obj, "sd_del", fresh_big(88)), delete_from=Host, attr_name="sd_del_attr")
Host.sd_attr = SelfDelAttrDesc()
Host.sd_del_attr = SelfDelAttrDesc()

h = Host()
h.sd_attr = fresh_tuple(19)
assert h.sd_val[0] == fresh_big(19)
del h.sd_del_attr
assert h.sd_del == fresh_big(88)
print(h.d[0] == fresh_big(1))
h.d = fresh_big(2)
print(h.d[0] == fresh_big(2))
del h.d
print(h.d[0] == fresh_big(99))
print(h.t[0] == fresh_big(3))
h.t = fresh_tuple(8)
print(h.captured[0] == fresh_big(8))
del h.t
print(h.deleted == fresh_big(77))
print(h.p == fresh_big(20))
h.p = fresh_big(30)
print(h._p == fresh_big(30))
del h.p
print(h._p == fresh_big(21))
print(h.cm(fresh_big(5))[0] == "Host")
print(Host.ncm()[1] == fresh_big(22))

# Custom __getattribute__, __getattr__, __setattr__, __delattr__ with fresh dynamic names & str subclasses
class Hooks:
    def __getattribute__(self, name):
        churn(15)
        if name == "miss_me":
            return object.__getattribute__(self, name)
        if name.startswith("dyn_"):
            return (fresh_str(name), fresh_big(40))
        return object.__getattribute__(self, name)
    def __getattr__(self, name):
        churn(15)
        return (fresh_str("fb_" + name), fresh_big(41))
    def __setattr__(self, name, value):
        churn(15)
        object.__setattr__(self, name, value)
    def __delattr__(self, name):
        churn(15)
        object.__delattr__(self, name)

hk = Hooks()
for i in range(40):
    nm = fresh_str("dyn_" + str(i))
    r = getattr(hk, nm)
    assert r[0] == nm and r[1] == fresh_big(40)
    sn = StrSub("miss_me")
    r2 = getattr(hk, sn)
    assert r2[0] == "fb_miss_me" and r2[1] == fresh_big(41)
    assert hasattr(hk, fresh_str("unknown_" + str(i)))
    setattr(hk, StrSub("stored_" + str(i % 5)), fresh_tuple(i))
    delattr(hk, StrSub("stored_" + str(i % 5)))

# Stress Symbols::last_dynamic cache reuse across GC
class Plain:
    pass
p = Plain()
p.alpha = fresh_big(1)
p.beta = fresh_big(2)
expected_alpha = fresh_big(1)
for i in range(60):
    k1 = fresh_str("alpha")
    assert getattr(p, k1) == expected_alpha
    assert hasattr(p, k1)
    expected_alpha = fresh_big(i)
    setattr(p, k1, expected_alpha)
    assert getattr(p, fresh_str("alpha")) == expected_alpha
    churn(15)
    # Allocate new strings that might reuse freed k1's address
    k2 = fresh_str("beta")
    assert getattr(p, k2) == fresh_big(2)
    assert not hasattr(p, fresh_str("never_interned_" + str(i)))

# str.format attribute lookup (get_attr_str) with Hooks, bound methods, wrapped functions, and nested specs!
class FormatObj:
    def __getattr__(self, name):
        churn(15)
        return fresh_big(50)
    def __format__(self, spec):
        churn(15)
        return fresh_str("[" + spec + "]")

class SpecObj:
    def __getattr__(self, name):
        churn(15)
        return fresh_str("10")

fo = FormatObj()
so = SpecObj()
print("{0.not_interned_field:{1.width}}".format(fo, so) == str(fresh_big(50)).rjust(10))
print("{0:{1.width}}".format(fo, so) == "[10]")

# BoundMethod attribute forwarding + classmethod/staticmethod copied names (__doc__, __annotations__)
def raw_fn():
    "raw_doc"
    return 1
class WithWrapped:
    cm = classmethod(raw_fn)
    sm = staticmethod(raw_fn)
    def m(self):
        return 2
raw_fn.extra_attr = fresh_big(60)
bm = WithWrapped().m
bm_fn = WithWrapped.m
bm_fn.dyn_bm = fresh_big(61)
print(getattr(bm, fresh_str("dyn_bm")) == fresh_big(61))
print(getattr(WithWrapped.__dict__["cm"], fresh_str("__doc__")) == "raw_doc")
print(getattr(WithWrapped.__dict__["sm"], fresh_str("__doc__")) == "raw_doc")
print("OK")
"#;

#[test]
fn descriptors_getattr_getattribute_and_dynamic_names() {
    let out = run_with_prelude(
        "descriptors_getattr_getattribute_and_dynamic_names",
        DESCRIPTORS_AND_DYNAMIC_NAMES,
    );
    assert!(out.ends_with("OK\n"));
}

const METACLASSES_AND_CLASS_CREATION: &str = r#"class CustomMap(dict):
    def __getitem__(self, k):
        churn(10)
        return dict.__getitem__(self, k)
    def __setitem__(self, k, v):
        churn(10)
        dict.__setitem__(self, k, v)
    def __delitem__(self, k):
        churn(10)
        dict.__delitem__(self, k)

class SetNameDesc:
    def __init__(self, delete_other=None):
        self.delete_other = delete_other
        self.seen = None
    def __set_name__(self, owner, name):
        churn(25)
        self.seen = (owner.__name__, name, fresh_big(1))
        if self.delete_other is not None:
            delattr(owner, self.delete_other)
            churn(25)

class Meta(type):
    @classmethod
    def __prepare__(mcls, name, bases, **kw):
        churn(20)
        return CustomMap()
    def __new__(mcls, name, bases, ns, **kw):
        churn(25)
        cls = super().__new__(mcls, name, bases, dict(ns), **kw)
        churn(20)
        return cls
    def __call__(cls, *args, **kw):
        churn(20)
        return super().__call__(*args, **kw)
    def __instancecheck__(cls, inst):
        churn(20)
        return super().__instancecheck__(inst)
    def __subclasscheck__(cls, sub):
        churn(20)
        return super().__subclasscheck__(sub)

class SubMeta(Meta):
    __new__ = GetDesc(lambda mcls, name, bases, ns, **kw: type.__new__(mcls, name, bases, ns, **kw))

class ReturnDesc:
    """Custom descriptor whose __get__ allocates garbage and returns a value directly."""
    def __init__(self, fn):
        self.fn = fn
    def __get__(self, obj, owner=None):
        churn(25)
        return self.fn(obj, owner)

class OwnerGetDesc:
    """Descriptor for class-level hooks like __init_subclass__ that binds owner."""
    def __init__(self, fn):
        self.fn = fn
    def __get__(self, obj, owner=None):
        churn(25)
        return CallableObj(self.fn, owner)

class Base(metaclass=Meta):
    __init_subclass__ = OwnerGetDesc(lambda cls, **kw: setattr(cls, "sub_kw", (kw, fresh_big(2))))
    def greet(self):
        return fresh_str("base")

class SubBase(Base, metaclass=SubMeta):
    pass

class MroEntry:
    def __mro_entries__(self, bases):
        churn(20)
        return (Base,)

class Derived(MroEntry(), metaclass=Meta, tag=fresh_big(3), extra=fresh_tuple(4)):
    __slots__ = ("slot_a", "slot_b")
    a = SetNameDesc(delete_other="b")
    b = SetNameDesc()
    __doc__ = ReturnDesc(lambda obj, owner=None: fresh_str("computed_doc"))
    def __init__(self, x, y=fresh_big(5)):
        churn(20)
        self.slot_a = x
        self.slot_b = y
    def greet(self):
        return super().greet() + fresh_str("_derived")

d = Derived(fresh_big(10), y=fresh_tuple(11))
print(d.slot_a == fresh_big(10), d.slot_b[0] == fresh_big(11))
print(d.greet() == "base_derived")
print(Derived.sub_kw[0]["tag"] == fresh_big(3))
print(Derived.a.seen[1] == "a", not hasattr(Derived, "b"))
print(Derived.__doc__ == "computed_doc")
print(isinstance(d, Derived), issubclass(Derived, Base))

# winner != metaclass path in new_class (calling Meta directly with SubBase in bases)
Dyn = Meta(fresh_str("Dyn"), (SubBase,), {"v": fresh_big(88)}, k=fresh_tuple(9))
print(type(Dyn) is SubMeta, Dyn.v == fresh_big(88))

# Custom __new__ behind GetDesc + custom __init__ behind GetDesc
class CustomNewInit:
    __new__ = GetDesc(lambda cls, *a, **kw: object.__new__(cls))
    __init__ = GetDesc(lambda self, x, **kw: setattr(self, "res", (x, kw, fresh_big(99))))

cni = CustomNewInit(fresh_big(7), k=fresh_tuple(8))
print(cni.res[0] == fresh_big(7), cni.res[1]["k"][0] == fresh_big(8))

# dir() inside class body with custom __prepare__ mapping
class DirBody(metaclass=Meta):
    x = fresh_big(1)
    y = fresh_tuple(2)
    names_in_body = dir()
print("x" in DirBody.names_in_body and "y" in DirBody.names_in_body)
print("OK")
"#;

#[test]
fn metaclasses_and_class_creation() {
    let out = run_with_prelude(
        "metaclasses_and_class_creation",
        METACLASSES_AND_CLASS_CREATION,
    );
    assert!(out.ends_with("OK\n"));
}

#[test]
fn dict_and_set_hash_eq_mutations_and_views() {
    let code = format!(
        r#"{PRELUDE}
class MutKey:
    def __init__(self, k, target=None):
        self.k = k
        self.target = target
    def __hash__(self):
        churn(15)
        return self.k
    def __eq__(self, other):
        churn(15)
        if self.target is not None:
            t = self.target
            self.target = None
            for i in range(20):
                t[fresh_big(100 + i)] = fresh_tuple(i)
            churn(20)
        if isinstance(other, MutKey):
            return self.k == other.k
        return False

# Dict lookup/insert/pop/setdefault/update/fromkeys/merge/|/|= with hash collisions & mutations
d = {{}}
k1 = MutKey(1, target=d)
d[k1] = fresh_big(1)
print(MutKey(1) in d, d[MutKey(1)] == fresh_big(1))
print(d.get(MutKey(2), fresh_tuple(2))[0] == fresh_big(2))
print(d.setdefault(MutKey(3), fresh_big(3)) == fresh_big(3))
print(d.pop(MutKey(3)) == fresh_big(3))

# Dict subclass with custom __iter__, __missing__ behind GetDesc
class MissingDict(dict):
    __missing__ = GetDesc(lambda self, key: (key, fresh_big(55)))
    def __iter__(self):
        churn(15)
        for k in dict.__iter__(self):
            churn(10)
            yield_val = k
        return dict.__iter__(self)

md = MissingDict()
md[fresh_big(1)] = fresh_tuple(1)
r = md[fresh_big(999)]
print(r[0] == fresh_big(999) and r[1] == fresh_big(55))
md2 = md.copy()
print(len(md2) == 1)

# Dict | and |= and dict.fromkeys with custom iterables
class PairIter:
    def __init__(self, n):
        self.i = 0
        self.n = n
    def __iter__(self):
        return self
    def __next__(self):
        churn(15)
        if self.i >= self.n:
            return next(iter(()))
        k = fresh_big(self.i)
        v = fresh_tuple(self.i)
        self.i += 1
        return (k, v)

d2 = {{fresh_big(0): fresh_big(0)}}
d2 |= PairIter(5)
print(len(d2) == 5)
d3 = dict.fromkeys(PairIter(4), fresh_tuple(7))
print(len(d3) == 4)

# Dict views: &, |, -, ^ (including different_items on dict_items ^ dict_items), ==, <, isdisjoint, repr
da = {{MutKey(1): fresh_big(1), MutKey(2): [1, 2]}}
db = {{MutKey(2): [1, 2], MutKey(3): fresh_big(3)}}
print(len(da.items() ^ db.items()) == 2)
print(len(da.keys() | PairIter(3)) == 5)
print(len(da.keys() & db.keys()) == 1)
print(len(da.keys() - db.keys()) == 1)
print(len(da.keys() ^ db.keys()) == 2)
print(da.keys().isdisjoint(PairIter(2)))
print(da.keys() == {{MutKey(1), MutKey(2)}})
print(len(repr(da.keys())) > 0, len(repr(da.items())) > 0, len(repr(da.values())) > 0)

# Set operations with custom iterables, unhashable set-in-set lookup, subclass __iter__
class SubSet(set):
    def __iter__(self):
        churn(15)
        return set.__iter__(self)

s1 = SubSet([MutKey(1), MutKey(2), frozenset([fresh_big(10)])])
s2 = {{MutKey(2), MutKey(3)}}
print({{fresh_big(10)}} in s1)
print(len(s1 | s2) == 4, len(s1 & s2) == 1, len(s1 - s2) == 2, len(s1 ^ s2) == 3)
print(len(s1.union(PairIter(3), PairIter(2))) >= 5)
print(len(s1.intersection(PairIter(3), [MutKey(2)])) == 0)
print(len(s1.difference(PairIter(3), [MutKey(2)])) == 2)
print(len(s1.symmetric_difference(PairIter(3))) == 6)
print(s1.issubset(PairIter(2)) == False)
print(s1.issuperset([MutKey(1), MutKey(2)]) == True)
print(s1.isdisjoint(PairIter(2)) == True)
print(len(repr(s1)) > 0)
print("OK")
"#
    );
    let out = run_both("dict_and_set_hash_eq_mutations_and_views", &code);
    assert!(out.ends_with("OK\n"));
}

const ITERATORS_SORTING_AND_FORMATTING: &str = r#"class FreshIter:
    def __init__(self, n, fail_len=False):
        self.i = 0
        self.n = n
        self.fail_len = fail_len
    def __len__(self):
        churn(20)
        return self.n
    def __iter__(self):
        churn(15)
        return self
    def __next__(self):
        churn(20)
        if self.i >= self.n:
            return next(iter(()))
        val = fresh_big(self.i)
        self.i += 1
        return val

# enumerate with big start, zip(strict=True) with >4 iterators (heap Vec path in next_of_all!), map, filter, iter(fn, sentinel)
e = list(enumerate(FreshIter(4), start=fresh_big(100)))
print(len(e) == 4, e[3][0] == fresh_big(100) + 3)

z = list(zip(FreshIter(3), FreshIter(3), FreshIter(3), FreshIter(3), FreshIter(3), FreshIter(3), strict=True))
print(len(z) == 3, len(z[0]) == 6)

m = list(map(CallableObj(lambda a, b, c, d, e: (a + b, fresh_tuple(1))), FreshIter(3), FreshIter(3), FreshIter(3), FreshIter(3), FreshIter(3)))
print(len(m) == 3)

f = list(filter(CallableObj(lambda x: (x % 2) == 0), FreshIter(6)))
print(len(f) == 3)

cnt = [0]
def gen_next():
    churn(20)
    cnt[0] += 1
    if cnt[0] == 4:
        return fresh_big(999)
    return fresh_big(cnt[0])
ci = list(iter(gen_next, fresh_big(999)))
print(len(ci) == 3)

# list.sort, sorted, min, max with key functions returning fresh BigInts, strings, tuples
class CompVal:
    def __init__(self, n):
        self.n = n
    __lt__ = GetDesc(lambda self, other: self.n < other.n)
    __eq__ = GetDesc(lambda self, other: self.n == other.n)

items = [fresh_big(5 - i) for i in range(6)]
s_sorted = sorted(FreshIter(6), key=lambda x: CompVal(fresh_big(10) - x), reverse=True)
print(len(s_sorted) == 6)
lst = [fresh_big(i) for i in range(40)]
lst.sort(key=lambda x: (fresh_big(100) - x, fresh_str("k")), reverse=True)
print(lst[0] == fresh_big(0) and lst[-1] == fresh_big(39))
print(max(FreshIter(5), key=lambda x: CompVal(x)) == fresh_big(4))
print(min(fresh_big(1), fresh_big(2), fresh_big(0), key=lambda x: CompVal(x)) == fresh_big(0))
print(sum(FreshIter(5), fresh_big(0)) == fresh_big(0) * 6 + 10)
print(all(FreshIter(4)), any(FreshIter(4)))

# Unpacking & starred unpacking & list slice assignment & list subclass extending itself
a, b, c = FreshIter(3)
print(a == fresh_big(0), c == fresh_big(2))
x, *mid, y = FreshIter(6)
print(x == fresh_big(0), len(mid) == 4, y == fresh_big(5))
target = [fresh_big(1), fresh_big(2), fresh_big(3), fresh_big(4)]
target[1:3] = FreshIter(5)
print(len(target) == 7)

class SelfList(list):
    def __iter__(self):
        churn(15)
        return list.__iter__(self)
sl = SelfList([fresh_big(1), fresh_big(2)])
sl.extend(sl)
print(len(sl) == 4)

# slice comparison with custom __eq__/__lt__ and fresh BigInts
s_a = slice(CompVal(1), CompVal(2), CompVal(3))
s_b = slice(CompVal(1), CompVal(3), CompVal(3))
print(s_a < s_b, s_a != s_b)

# range search / contains / count / index with non-int object triggering GC
class RangeProbe:
    def __eq__(self, other):
        churn(15)
        return other == (1 << 60) + 2
rg = range(1 << 60, (1 << 60) + 6)
print(RangeProbe() in rg, rg.count(RangeProbe()) == 1, rg.index(RangeProbe()) == 2)

# bytes(iterable) and int.from_bytes(iterable)
class ByteIter:
    def __init__(self, n):
        self.i = 0
        self.n = n
    def __len__(self):
        churn(15)
        return self.n
    def __iter__(self):
        return self
    def __next__(self):
        churn(15)
        if self.i >= self.n:
            return next(iter(()))
        v = self.i + 1
        self.i += 1
        class Idx:
            __index__ = GetDesc(lambda s: v)
        return Idx()
b_obj = bytes(ByteIter(5))
print(b_obj == b"\x01\x02\x03\x04\x05")
print(int.from_bytes(ByteIter(3), "big") == 0x010203)

# % formatting with mapping and fresh objects
class FmtMap:
    def __getitem__(self, k):
        churn(15)
        return fresh_big(7)
print(("%(a)s-%(b)d" % FmtMap()) == f"{fresh_big(7)}-{fresh_big(7)}")
print("OK")
"#;

#[test]
fn iterators_keys_sorting_unpacking_and_percent_format() {
    let out = run_with_prelude(
        "iterators_keys_sorting_unpacking_and_percent_format",
        ITERATORS_SORTING_AND_FORMATTING,
    );
    assert!(out.ends_with("OK\n"));
}

const KEYWORDS_DEFAULTS_AND_CLOSURES: &str = r#"class StrSub(str):
    def __eq__(self, other):
        churn(15)
        return str.__eq__(self, other)
    def __hash__(self):
        churn(15)
        return str.__hash__(self)
    def __str__(self):
        churn(15)
        return fresh_str(str.__str__(self))

# Closures + defaults + kwdefaults + keyword spread + str subclass keywords
def make_closure(seed):
    cell_val = fresh_big(seed)
    def inner(a, b=fresh_big(1), *, c=fresh_big(2), **kw):
        nonlocal cell_val
        churn(15)
        old = cell_val
        cell_val = fresh_big(seed + 1)
        return (old, a, b, c, kw)
    return inner

fn = make_closure(10)
res1 = fn(fresh_big(1), **{"c": fresh_tuple(2), StrSub("extra"): fresh_big(3)})
print(res1[0] == fresh_big(10), res1[3][0] == fresh_big(2), res1[4]["extra"] == fresh_big(3))

# Mutate __defaults__ and __kwdefaults__ during keyword __eq__!
def mut_target(a=1, b=2, *, k=3):
    return (a, b, k)

class MutatingKey(str):
    def __eq__(self, other):
        churn(15)
        mut_target.__defaults__ = (fresh_big(50), fresh_big(51))
        mut_target.__kwdefaults__ = {"k": fresh_big(52)}
        return str.__eq__(self, other)
    def __hash__(self):
        churn(15)
        return str.__hash__(self)

r_mut = mut_target(**{MutatingKey("a"): fresh_big(99)})
print(r_mut == (fresh_big(99), fresh_big(51), fresh_big(52)))

# CallSpread into BoundMethod, StaticMethod, CallableObj, Class, NativeFunction with deep stack growth!
def deep_grow(n, payload):
    if n == 0:
        churn(20)
        return payload
    local_a = fresh_big(n)
    local_b = fresh_tuple(n)
    r = deep_grow(n - 1, payload)
    assert local_a == fresh_big(n) and local_b[0] == fresh_big(n)
    return r

class GrowTarget:
    def __init__(self, x, y):
        self.x = deep_grow(40, x)
        self.y = y
    def method(self, a, b):
        return deep_grow(35, (self.x, a, b))

gt = GrowTarget(fresh_big(1), fresh_big(2))
args_list = [fresh_big(3), fresh_big(4)]
kw_dict = {StrSub("b"): fresh_big(4)}
print(gt.method(*args_list)[0] == fresh_big(1))
print(gt.method(fresh_big(3), **kw_dict)[2] == fresh_big(4))
sm = staticmethod(lambda *a, **kw: deep_grow(30, (a, kw)))
print(sm(*args_list, **{StrSub("z"): fresh_big(9)})[1]["z"] == fresh_big(9))

# Trigger op_call_other direct native path, op_call_method_fast, op_call_dict_get,
# op_for_iter_other, op_load_method_other, op_set_attr_other, op_get_attr_other,
# op_set_item_other, op_get_item_other while stack grows!
class GrowOps:
    def __init__(self):
        self.store = {}
    def __getitem__(self, k):
        return deep_grow(30, k)
    def __setitem__(self, k, v):
        self.store[k] = deep_grow(30, v)
    def __getattr__(self, name):
        return deep_grow(30, name)
    def __setattr__(self, name, value):
        if name == "store":
            object.__setattr__(self, name, value)
        else:
            object.__setattr__(self, name, deep_grow(30, value))
    def __iter__(self):
        self.idx = 0
        return self
    def __next__(self):
        if self.idx >= 3:
            return next(iter(()))
        self.idx += 1
        return deep_grow(30, fresh_big(self.idx))

go = GrowOps()
v_keep = fresh_big(77)
go[fresh_big(1)] = fresh_tuple(2)
assert go[fresh_big(1)] == fresh_big(1)
go.dyn_field = fresh_tuple(3)
assert go.dyn_field[0] == fresh_big(3)
assert go.missing_field == "missing_field"
seen = [x for x in go]
assert len(seen) == 3 and v_keep == fresh_big(77)
d_fast = {"a": fresh_big(1)}
assert d_fast.get("a") == fresh_big(1)
assert d_fast.get("b", fresh_big(2)) == fresh_big(2)
assert d_fast.get(StrSub("a"), fresh_big(3)) == fresh_big(1)
print("OK")
"#;

#[test]
fn keywords_defaults_closures_and_run_loop_stack_growth() {
    let out = run_with_prelude(
        "keywords_defaults_closures_and_run_loop_stack_growth",
        KEYWORDS_DEFAULTS_AND_CLOSURES,
    );
    assert!(out.ends_with("OK\n"));
}

#[test]
fn replace_e569f9c_edge_cases_and_error_paths() {
    let code = format!(
        r#"{PRELUDE}
class CountIdx:
    def __init__(self, n):
        self.n = n
    def __index__(self):
        churn(20)
        return self.n

class StrSub(str): pass
class BytesSub(bytes): pass

# Small lengths 0..=33 (exercises copy_short 0,1,2,4,8,16,32 and >32 paths), >16 matches spilling MatchOffsets to Vec
for n in range(0, 36):
    s = "a" * n
    assert s.replace("a", "b", CountIdx(n)) == "b" * n
    assert s.replace("a", "xy", CountIdx(20)) == ("xy" * min(n, 20)) + ("a" * max(0, n - 20))
    assert s.replace("", "z", CountIdx(n + 1)) == ("za" * n) + "z"
    b = b"a" * n
    assert b.replace(b"a", b"xy", CountIdx(20)) == (b"xy" * min(n, 20)) + (b"a" * max(0, n - 20))

# Repetitive prefixes (triggers false_positives >= 16 Two-Way fallback)
rep = ("aaaaaaaaab" * 25) + "aaaaaaaaac"
assert rep.replace("aaaaaac", "Z") == ("aaaaaaaaab" * 25) + "aaaZ"
assert rep.encode().replace(b"aaaaaac", b"Z") == (("aaaaaaaaab" * 25) + "aaaZ").encode()

# Non-ASCII lead byte (>= 0x80) Two-Way path
uni = "äöü" * 30
assert uni.replace("ö", "Ö", CountIdx(25)).count("Ö") == 25
assert uni.replace("", "•", CountIdx(5)).startswith("•ä•ö•ü•ä•")

# Subclasses return plain str / bytes even on no-op (limit==0 or old==new or not found)
ss = StrSub("hello")
bs = BytesSub(b"hello")
assert type(ss.replace("x", "y")) is str
assert type(ss.replace("h", "h")) is str
assert type(ss.replace("h", "j", CountIdx(0))) is str
assert type(bs.replace(b"x", b"y")) is bytes
assert type(bs.replace(b"h", b"j", CountIdx(0))) is bytes

# Sequence * BigInt > 2^47 on empty subclass (exercises protocol::repeat unrooted BigInt count)
class EmptyList(list): pass
class EmptyStr(str): pass
class EmptyBytes(bytes): pass
class EmptyTuple(tuple): pass
assert EmptyList() * (1 << 50) == []
assert EmptyStr() * (1 << 50) == ""
assert EmptyBytes() * (1 << 50) == b""
assert EmptyTuple() * (1 << 50) == ()

print("OK")
"#
    );
    let out = run_both("replace_e569f9c_edge_cases_and_error_paths", &code);
    assert!(out.ends_with("OK\n"));
}

#[test]
fn duplicate_keyword_custom_mapping_and_wrong_init_return() {
    let dup_code = format!(
        r#"{PRELUDE}
class FreshKeyMap:
    def keys(self):
        churn(20)
        return [fresh_str("x"), fresh_str("x")]
    def __getitem__(self, k):
        churn(20)
        return fresh_big(1)

class FunkyCallee:
    def __getattr__(self, name):
        churn(20)
        if name == "__qualname__":
            return fresh_str("Funky")
        return object.__getattribute__(self, name)
    def __call__(self, **kw):
        return kw

FunkyCallee()(x=1, **FreshKeyMap())
"#
    );
    run_expect_error(
        "duplicate_keyword_custom_mapping",
        &dup_code,
        "got multiple values for keyword argument 'x'",
    );

    let bad_init = format!(
        r"{PRELUDE}
class BadInit:
    def __init__(self, x):
        churn(20)
        return fresh_big(x)
BadInit(5)
"
    );
    run_expect_error(
        "bad_init_return",
        &bad_init,
        "__init__() should return None",
    );
}

#[test]
fn stop_handle_during_replace() {
    // Verify bytes.replace / str.replace stop cleanly (never OOM / hang)
    let source = r#"
s = "ab" * 200000
for i in range(500):
    s.replace("a", "c")
"#;
    let program = compile(source, "stop_replace.py").unwrap();
    let mut engine = Engine::builder().output(Capture::default()).build();
    let stop = engine.stop_handle();
    stop.stop();
    let res = engine.run(&program);
    assert_eq!(res, Err(RunError::Stopped));
}

const EXTRA_GC_CORNERS: &str = r#"# 1. super() with descriptor in base that deletes itself during __get__, plus cell on self
class SBase:
    pass
SBase.val = GetDesc(lambda self, x: (x, fresh_big(1)), delete_from=SBase, attr_name="val")

class SSub(SBase):
    def run(self, x):
        def capture_self():
            return self
        churn(15)
        r = super().val(x)
        assert capture_self() is self
        return r

ss = SSub()
print(ss.run(fresh_big(5))[0] == fresh_big(5))

# 2. property subclass .getter/.setter/.deleter where __init__ triggers GC
class SubProp(property):
    def __init__(self, fget=None, fset=None, fdel=None, doc=None):
        churn(20)
        super().__init__(fget, fset, fdel, doc)

class WithSubProp:
    p = SubProp(lambda self: fresh_big(1))
    p = p.setter(lambda self, v: setattr(self, "v", v))
    p = p.deleter(lambda self: setattr(self, "v", fresh_big(2)))

wsp = WithSubProp()
assert wsp.p == fresh_big(1)
wsp.p = fresh_tuple(3)
assert wsp.v[0] == fresh_big(3)
del wsp.p
assert wsp.v == fresh_big(2)

# 3. classmethod/staticmethod wrapping an object with __getattr__ (for copied __doc__/__name__/__annotations__)
class WrappedObj:
    def __getattr__(self, name):
        churn(20)
        return fresh_str("wrapped_" + name)
    def __call__(self, *a):
        churn(15)
        return (fresh_big(7), a)

class HoldWrapped:
    cm = classmethod(WrappedObj())
    sm = staticmethod(WrappedObj())

cm_obj = HoldWrapped.__dict__["cm"]
sm_obj = HoldWrapped.__dict__["sm"]
assert getattr(cm_obj, fresh_str("__doc__")) is None
assert getattr(cm_obj, fresh_str("__annotations__")) == "wrapped___annotations__"
assert getattr(sm_obj, fresh_str("__name__")) == "wrapped___name__"
assert object.__getattribute__(cm_obj, fresh_str("__qualname__")) == "wrapped___qualname__"

# 4. list mutation inside __eq__ during in / index / count / remove / list == list / list < list
mut_list = [fresh_big(1), fresh_big(2), fresh_big(3)]
class ListMutator:
    def __init__(self, mode):
        self.mode = mode
        self.calls = 0
    def __eq__(self, other):
        churn(20)
        self.calls += 1
        if self.mode == "shrink" and len(mut_list) > 1:
            mut_list.pop()
            churn(15)
        elif self.mode == "clear":
            mut_list.clear()
            churn(15)
        return False
    def __lt__(self, other):
        churn(20)
        return True

assert (ListMutator("shrink") in mut_list) == False
mut_list = [fresh_big(1), fresh_big(2), fresh_big(3)]
assert mut_list.count(ListMutator("clear")) == 0
l1 = [ListMutator("none"), fresh_big(1)]
l2 = [fresh_big(2), fresh_big(3)]
assert (l1 < l2) == True

# 5. Self-referential repr() with GC-triggering element __repr__
class ReprChurn:
    def __repr__(self):
        churn(20)
        return fresh_str("RC(" + str(fresh_big(9)) + ")")

cyc_list = [ReprChurn()]
cyc_list.append(cyc_list)
assert "[...]" in repr(cyc_list)
cyc_dict = {"k": ReprChurn()}
cyc_dict["self"] = cyc_dict
assert "{...}" in repr(cyc_dict)
assert "RC(" in repr(cyc_dict.keys()) or len(repr(cyc_dict.keys())) > 0
assert "RC(" in repr(cyc_dict.items())

class ReprInst:
    pass
ri = ReprInst()
ri.a = ReprChurn()
ri.me = ri.__dict__
assert "{...}" in repr(ri.__dict__)
assert "{...}" in str(ri.__dict__)

# 6. Comprehensions + display unpacking [*it, x], {*it, x}, {**m, k: v} with GC on every step
class BigGen:
    def __init__(self, n):
        self.i = 0
        self.n = n
    def __len__(self):
        churn(15)
        return self.n
    def __iter__(self):
        return self
    def __next__(self):
        churn(15)
        if self.i >= self.n:
            return next(iter(()))
        v = fresh_big(self.i)
        self.i += 1
        return v

class BigMap:
    def keys(self):
        churn(15)
        return [fresh_str("k" + str(i)) for i in range(4)]
    def __getitem__(self, k):
        churn(15)
        return fresh_big(len(k))

unpacked_list = [fresh_big(99), *BigGen(4), fresh_tuple(1)]
assert len(unpacked_list) == 6
unpacked_set = {fresh_big(99), *BigGen(4)}
assert len(unpacked_set) == 5
unpacked_dict = {**BigMap(), fresh_str("extra"): fresh_big(100)}
assert len(unpacked_dict) == 5

# 7. CallSpread with custom iterable + custom mapping + stack growth inside __init__
def spread_fn(*a, **kw):
    churn(20)
    return (len(a), len(kw), a[0] if a else None)

sp_res = spread_fn(*BigGen(5), **BigMap())
assert sp_res[0] == 5 and sp_res[1] == 4 and sp_res[2] == fresh_big(0)

# 8. __init__ with deep stack growth returning None (op_return_init)
def recurse(n):
    if n == 0:
        churn(20)
        return fresh_big(42)
    x = fresh_big(n)
    r = recurse(n - 1)
    assert x == fresh_big(n)
    return r

class DeepInit:
    def __init__(self, depth):
        self.v = recurse(depth)

di = DeepInit(50)
assert di.v == fresh_big(42)

# 9. Empty sequence * Idx returning 1 << 50 (through __index__ descriptor)
class BigIdx:
    __index__ = GetDesc(lambda self: 1 << 50)
assert [] * BigIdx() == []
assert () * BigIdx() == ()
assert "" * BigIdx() == ""
assert b"" * BigIdx() == b""

# 10. Nested BoundMethod attribute lookup and calling with GC
class InnerC:
    def f(self, a, b):
        churn(20)
        return (self, a, b, fresh_big(3))
ic = InnerC()
bm1 = ic.f
# Call bound method through __call__ with fresh args
r_bm = bm1.__call__(fresh_big(1), fresh_tuple(2))
assert r_bm[1] == fresh_big(1) and r_bm[2][0] == fresh_big(2)

# 11. format() and f-string with __format__ returning str subclass + spec with nested field
class StrSubFmt(str):
    pass
class FmtSub:
    def __format__(self, spec):
        churn(20)
        return StrSubFmt("SUB:" + spec + ":" + str(fresh_big(4)))
fs = FmtSub()
res_fmt = "{0:{1}}".format(fs, fresh_str("abc"))
assert type(res_fmt) is StrSubFmt and res_fmt.startswith("SUB:abc:")

# 12. str.format attribute lookup with fresh unrooted object and uninterned name (get_attr_str)
class DynAttrTarget:
    def __getattr__(self, name):
        churn(20)
        return name + ":" + str(fresh_big(9))

class DynAttrMaker:
    @property
    def make(self):
        churn(20)
        return DynAttrTarget()

fmt_dyn = "{0.make.uninterned_fmt_field_xyz}".format(DynAttrMaker())
assert fmt_dyn == "uninterned_fmt_field_xyz:" + str(fresh_big(9))

# 13. Class __doc__ descriptor (read_member -> read_doc -> vm.bind)
class DocDesc:
    def __get__(self, obj, owner=None):
        churn(25)
        return fresh_str("doc:" + str(fresh_big(11)))

class HasDocDesc:
    __doc__ = DocDesc()

assert HasDocDesc.__doc__ == "doc:" + str(fresh_big(11))

print("EXTRA_OK")
"#;

#[test]
fn extra_adversarial_gc_corners() {
    let out = run_with_prelude("extra_adversarial_gc_corners", EXTRA_GC_CORNERS);
    assert!(out.ends_with("EXTRA_OK\n"));
}

#[test]
fn rejected_generator_resume_leaves_the_saved_frame_intact() {
    let source = r"
def g():
    try:
        raise LookupError('saved')
    except LookupError as e:
        yield [1]
        yield e.args

def deeper():
    try:
        next(it)
    except RecursionError:
        print('limit')

it = g()
deeper()
print(next(it))
deeper()
print(next(it))
";
    let capture = Capture::default();
    let mut engine = Engine::builder()
        .collect_always(true)
        .recursion_limit(2)
        .output(capture.clone())
        .build();
    engine.run(&compile(source, "depth.py").unwrap()).unwrap();
    engine.close().unwrap();
    assert_eq!(
        &*capture.0.lock().unwrap(),
        b"limit\n[1]\nlimit\n('saved',)\n"
    );
}

#[test]
fn generator_shutdown_bounds_repeated_scheduling() {
    let source = r"
def g():
    global saved
    try:
        yield
    finally:
        saved = g()
        next(saved)

saved = g()
next(saved)
";
    let mut engine = Engine::builder().collect_always(true).build();
    engine
        .run(&compile(source, "shutdown.py").unwrap())
        .unwrap();
    let Err(RunError::Python(error)) = engine.close() else {
        panic!("shutdown must report unfinished cleanup");
    };
    assert_eq!(error.message, "generator cleanup did not finish");
}

#[test]
fn deep_delegation_uses_vm_frames_for_send_throw_and_close() {
    let source = r"
def leaf():
    try:
        try:
            print((yield 'start'))
            yield 'middle'
        except LookupError:
            return (3, 4)
    finally:
        print('closed')

def layer(inner):
    return (yield from inner)

class Pause:
    def __await__(self):
        return leaf()

async def task(inner):
    return await inner

for asynchronous in [False, True]:
    for close in [False, True]:
        g = Pause() if asynchronous else leaf()
        for i in range(600):
            g = task(g) if asynchronous else layer(g)
        print(g.send(None), g.send(7))
        if close:
            print(g.close())
        else:
            try:
                g.throw(LookupError)
            except StopIteration as e:
                print(e.value)
";
    let capture = Capture::default();
    let mut engine = Engine::builder().output(capture.clone()).build();
    engine.run(&compile(source, "chain.py").unwrap()).unwrap();
    engine.close().unwrap();
    assert_eq!(
        &*capture.0.lock().unwrap(),
        b"7\nstart middle\nclosed\n(3, 4)\n7\nstart middle\nclosed\nNone\n"
            .repeat(2)
            .as_slice()
    );
}

#[test]
fn rejected_delegation_preserves_the_unentered_child() {
    let source = r"
def child():
    try:
        yield 'ready'
        yield 'resumed'
    finally:
        print('closed')

def wrap(g):
    yield from g

def deeper(g, action):
    try:
        if action == 'throw':
            g.throw(KeyError)
        elif action == 'close':
            g.close()
        else:
            next(g)
    except RecursionError:
        print('limit')

for action in ['send', 'throw', 'close']:
    inner = child()
    outer = wrap(wrap(inner))
    print(next(outer))
    deeper(outer, action)
    print(next(inner))
    inner.close()
";
    let capture = Capture::default();
    let mut engine = Engine::builder()
        .collect_always(true)
        .recursion_limit(4)
        .output(capture.clone())
        .build();
    engine.run(&compile(source, "limit.py").unwrap()).unwrap();
    engine.close().unwrap();
    assert_eq!(
        &*capture.0.lock().unwrap(),
        b"ready\nlimit\nresumed\nclosed\n".repeat(3).as_slice()
    );
}

#[test]
fn generator_cleanup_stop_keeps_the_error_without_calling_python() {
    struct StopOnWrite(Arc<std::sync::OnceLock<kringel::StopHandle>>);
    impl Write for StopOnWrite {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            self.0.get().unwrap().stop();
            Err(io::Error::other("output failed"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let source = r"
called = False
class E(Exception):
    def __str__(self):
        global called
        called = True
        return 'ran Python after stop'
try:
    raise E('initial')
except E:
    print()
";
    let handle = Arc::new(std::sync::OnceLock::new());
    let mut engine = Engine::builder()
        .output(StopOnWrite(handle.clone()))
        .build();
    handle.set(engine.stop_handle()).unwrap();
    let Err(RunError::Python(error)) = engine.run(&compile(source, "stopped.py").unwrap()) else {
        panic!("lost the output failure");
    };
    assert_eq!(error.type_name, "OSError");
    assert_eq!(error.message, "output failed");
    assert_eq!(error.chain.len(), 1);
    let context = error.chain.first().unwrap();
    assert_eq!(context.type_name, "E");
    assert_eq!(context.traceback.first().unwrap().line, 9);
    engine
        .run(&compile("assert not called", "reuse.py").unwrap())
        .unwrap();
    assert_eq!(context.message, "initial");
}

#[test]
fn generator_cleanup_closes_delegators_before_children() {
    let source = r"
def child():
    try:
        yield 'open'
    finally:
        raise ValueError('child')

def middle():
    yield from child()

def parent():
    try:
        yield from middle()
    except ValueError as error:
        print('caught', error)

outer = parent()
print(next(outer))
inner = outer.gi_yieldfrom.gi_yieldfrom
";
    for finish in [
        "outer.close()",
        "",
        "del inner, outer\nfor i in range(3):\n    list([i])",
    ] {
        let capture = Capture::default();
        let mut engine = Engine::builder()
            .output(capture.clone())
            .collect_always(true)
            .build();
        let program = compile(&format!("{source}\n{finish}\n"), "delegation.py").unwrap();
        engine.run(&program).unwrap();
        engine.close().unwrap();
        assert_eq!(&*capture.0.lock().unwrap(), b"open\ncaught child\n");
    }
}
