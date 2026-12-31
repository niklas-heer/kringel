//! Checks what the compiler finds out about the names of a file.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

mod common;

use std::collections::BTreeSet;
use std::fmt::Write;

use kringel_compiler::{
    CompileErrorKind, Place, Preparation, ScopeKind, ScopeNames, compile, scope_names,
};

use common::{describe, error, python};

fn scopes(source: &str) -> Vec<ScopeNames> {
    scope_names(source, "app.py").unwrap_or_else(|error| panic!("{error}\n{source}"))
}

/// Shows a scope in one line: its locals, its free names, the registers of the
/// function around it that hold their cells, and the place of each name.
fn line(scope: &ScopeNames) -> String {
    let mut text = scope.name.clone();
    if !scope.locals.is_empty() {
        write!(text, " [{}]", scope.locals.join(" ")).unwrap();
    }
    if !scope.free.is_empty() {
        let free = scope.free.join(" ");
        write!(text, " free [{free}] from {:?}", scope.closure).unwrap();
    }
    text.push(':');
    for (name, place) in &scope.places {
        write!(text, " {name}={place:?}").unwrap();
    }
    text
}

/// Compares all scopes except the module.
fn assert_names(source: &str, expected: &[&str]) {
    let scopes = scopes(source);
    let actual: Vec<_> = scopes.iter().skip(1).map(line).collect();
    assert_eq!(actual, expected, "\n{source}");
}

#[test]
fn names_of_a_module_are_global() {
    let scopes = scopes("import a.b, c.d as e\nx = y\ndel z\nfor i in x: pass");
    let [module] = scopes.as_slice() else {
        panic!("{scopes:?}")
    };
    assert_eq!(
        line(module),
        "<module>: a=Global e=Global x=Global y=Global z=Global i=Global"
    );
}

#[test]
fn assigned_names_are_locals() {
    assert_names(
        "def f(a, /, b, *c, d, **e):\n x = y\n x = z",
        // The order of the locals is the one that calls need.
        &[
            "f [a b d c e x]: a=Local(0) b=Local(1) d=Local(2) c=Local(3) e=Local(4) x=Local(5) y=Global z=Global",
        ],
    );
}

#[test]
fn every_way_to_assign_makes_a_local() {
    let source = "\
def f():
    a = b = 1
    c += 1
    (d, [e, *g]) = 1
    h: 1
    i: 1 = 1
    for j in 1: pass
    with 1 as k, 1 as (l, m): pass
    try: pass
    except 1 as n: pass
    import o.oo, p as q
    from r import s, t as u
    def v(): pass
    class w: pass
    (x := 1)
    del y
    match 1:
        case [z, *aa] | {1: bb, **cc} | dd(ee, ff=gg) | (1 as hh): pass
    ii.x = jj[1] = 1
    (kk): 1
";
    let scopes = scopes(source);
    let locals = scopes[1].locals.join(" ");
    assert_eq!(
        locals,
        "a b c d e g h i j k l m n o q s u v w x y z aa bb cc ee gg hh"
    );
    for (name, place) in &scopes[1].places {
        let is_local = matches!(place, Place::Local(_));
        assert_eq!(is_local, scopes[1].locals.contains(name), "{name}");
    }
}

#[test]
fn an_inner_function_captures_a_variable() {
    assert_names(
        "def f():\n x = 1\n y = 1\n def g():\n  return x",
        &[
            "f [x y g]: x=Cell(0) y=Local(1) g=Local(2)",
            "g free [x] from [0]: x=Cell(0)",
        ],
    );
}

#[test]
fn an_inner_function_captures_a_parameter() {
    assert_names(
        "def f(a, b):\n return lambda c: b + c",
        &[
            "f [a b]: a=Local(0) b=Cell(1)",
            "<lambda> [c] free [b] from [1]: c=Local(0) b=Cell(1)",
        ],
    );
}

#[test]
fn a_captured_name_goes_through_every_function_between() {
    assert_names(
        "def f(x):\n def g(y):\n  def h():\n   return z, x, y\n  z = 1",
        &[
            "f [x g]: x=Cell(0) g=Local(1)",
            "g [y h z] free [x] from [0]: y=Cell(0) h=Local(1) z=Cell(2)",
            // CPython sorts them too.
            "h free [x y z] from [3, 0, 2]: z=Cell(2) x=Cell(0) y=Cell(1)",
        ],
    );
}

#[test]
fn global_hides_the_variable_of_a_function() {
    assert_names(
        "def f():\n x = 1\n def g():\n  global x\n  x = 2\n  def h():\n   return x",
        &[
            "f [x g]: x=Local(0) g=Local(1)",
            "g [h]: x=Global h=Local(0)",
            "h: x=Global",
        ],
    );
}

#[test]
fn a_local_hides_a_global_statement_further_out() {
    assert_names(
        "def f():\n global x\n def g(x):\n  def h():\n   return x",
        &[
            "f [g]: x=Global g=Local(0)",
            "g [x h]: x=Cell(0) h=Local(1)",
            "h free [x] from [0]: x=Cell(0)",
        ],
    );
}

#[test]
fn nonlocal_assigns_the_variable_of_a_function() {
    assert_names(
        "def f():\n x = 1\n def g():\n  def h():\n   nonlocal x\n   x = 2",
        &[
            "f [x g]: x=Cell(0) g=Local(1)",
            "g [h] free [x] from [0]: h=Local(0)",
            "h free [x] from [1]: x=Cell(0)",
        ],
    );
}

#[test]
fn an_import_before_global_is_global() {
    assert_names(
        "def f():\n import x.y\n import z\n global x",
        &["f [z]: x=Global z=Local(0)"],
    );
}

#[test]
fn names_in_a_class_body_are_in_its_namespace() {
    assert_names(
        "x = 1\nclass C:\n y = x\n global z\n z = x\n def f(self):\n  return x, y, z",
        &[
            "C [.namespace]: y=ClassLocal x=ClassLocal z=Global f=ClassLocal",
            "f [self]: self=Local(0) x=Global y=Global z=Global",
        ],
    );
}

#[test]
fn a_class_body_reads_the_variable_of_a_function() {
    assert_names(
        "def f(x, y, z):\n class C:\n  x\n  y\n  y = 1\n  z\n  del z",
        &[
            "f [x y z C]: x=Cell(0) y=Local(1) z=Local(2) C=Local(3)",
            "C [.namespace] free [x] from [0]: x=ClassFree(1) y=ClassLocal z=ClassLocal",
        ],
    );
}

#[test]
fn nonlocal_in_a_class_body_assigns_the_variable_of_a_function() {
    assert_names(
        "def f(x):\n class C:\n  nonlocal x\n  x = 1",
        &[
            "f [x C]: x=Cell(0) C=Local(1)",
            "C [.namespace] free [x] from [0]: x=ClassFree(1)",
        ],
    );
}

#[test]
fn a_method_does_not_see_the_names_of_its_class() {
    assert_names(
        "def f(x):\n class C:\n  x = 1\n  def g(self):\n   return x",
        &[
            "f [x C]: x=Cell(0) C=Local(1)",
            "C [.namespace] free [x] from [0]: x=ClassLocal g=ClassLocal",
            "g [self] free [x] from [1]: self=Local(0) x=Cell(1)",
        ],
    );
}

#[test]
fn super_and_class_capture_the_class() {
    for (body, places) in [
        ("super()", "super=Global __class__=Cell(1)"),
        ("__class__", "__class__=Cell(1)"),
    ] {
        assert_names(
            &format!("class C:\n def f(self):\n  {body}\n x = 1"),
            &[
                "C [.namespace __class__]: f=ClassLocal x=ClassLocal",
                &format!("f [self] free [__class__] from [1]: self=Local(0) {places}"),
            ],
        );
    }
    // These do not.
    assert_names(
        "class C:\n super\n __class__\n def f(super): super = 1",
        &[
            "C [.namespace]: super=ClassLocal __class__=ClassLocal f=ClassLocal",
            "f [super]: super=Local(0)",
        ],
    );
    assert_names(
        "def f():\n return super()",
        &["f: super=Global __class__=Global"],
    );
}

#[test]
fn class_goes_through_every_function_between() {
    assert_names(
        "class C:\n def f(self):\n  def g():\n   return lambda: super()",
        &[
            "C [.namespace __class__]: f=ClassLocal",
            "f [self g] free [__class__] from [1]: self=Local(0) g=Local(1)",
            "g free [__class__] from [2]:",
            "<lambda> free [__class__] from [0]: super=Global __class__=Cell(0)",
        ],
    );
}

#[test]
fn class_belongs_to_the_nearest_class() {
    assert_names(
        "class C:\n class D:\n  __class__\n  def f(self): __class__",
        &[
            "C [.namespace __class__]: D=ClassLocal",
            "D [.namespace __class__] free [__class__] from [1]: __class__=ClassFree(2) f=ClassLocal",
            "f [self] free [__class__] from [1]: self=Local(0) __class__=Cell(1)",
        ],
    );
}

#[test]
fn a_comprehension_has_its_own_variables() {
    assert_names(
        "def f(x, y):\n [x + y for x in x]\n {x: z for x in y for z in x}",
        &[
            "f [x y x x z]: x=Local(0) y=Local(1)",
            "<listcomp>: x=Local(2) y=Local(1)",
            "<dictcomp>: x=Local(3) z=Local(4)",
        ],
    );
    let scopes = scopes("x = [x for x in y]");
    assert_eq!(line(&scopes[0]), "<module> [x]: x=Global y=Global");
    assert_eq!(line(&scopes[1]), "<listcomp>: x=Local(0)");
}

#[test]
fn a_function_in_a_comprehension_captures_its_variable() {
    assert_names(
        "def f(x, y):\n return {lambda: (x, y) for x in x}, x",
        &[
            "f [x y x]: x=Local(0) y=Cell(1)",
            "<setcomp>: x=Cell(2)",
            "<lambda> free [x y] from [2, 1]: x=Cell(0) y=Cell(1)",
        ],
    );
}

#[test]
fn nested_comprehensions_share_the_registers_of_their_function() {
    assert_names(
        "def f():\n return [[a + b + c for b in a] for a in c]",
        &[
            "f [a b]: c=Global",
            "<listcomp>: a=Local(0)",
            "<listcomp>: b=Local(1) a=Local(0) c=Global",
        ],
    );
}

#[test]
fn a_comprehension_in_a_class_body_does_not_see_the_names_of_the_class() {
    assert_names(
        "def f(x):\n class C:\n  x = 1\n  y = 2\n  [x + y + z for z in x]",
        &[
            "f [x C]: x=Cell(0) C=Local(1)",
            "C [.namespace z] free [x] from [0]: x=ClassLocal y=ClassLocal",
            "<listcomp>: z=Local(1) x=Cell(2) y=Global",
        ],
    );
}

/// The comprehension runs before the class exists, but the `lambda` can run later.
/// `CPython` 3.12 has the same rule and fails with an internal error for the `lambda`.
#[test]
fn a_comprehension_in_a_class_body_does_not_know_the_class() {
    assert_names(
        "class C:\n [__class__ for x in y]",
        &[
            "C [.namespace x]: y=ClassLocal",
            "<listcomp>: x=Local(1) __class__=Global",
        ],
    );
    assert_names(
        "class C:\n [lambda: __class__ for x in y]",
        &[
            "C [.namespace __class__ x]: y=ClassLocal",
            "<listcomp>: x=Local(2)",
            "<lambda> free [__class__] from [1]: __class__=Cell(0)",
        ],
    );
}

/// `CPython` 3.12 mixes the two up and raises `UnboundLocalError`. Version 3.11 does
/// what the language reference says.
#[test]
fn comprehensions_do_not_share_names_with_each_other() {
    assert_names(
        "def f(x):\n def g():\n  return [1 for x in 1], [x for y in 1]",
        &[
            "f [x g]: x=Cell(0) g=Local(1)",
            "g [x y] free [x] from [0]:",
            "<listcomp>: x=Local(0)",
            "<listcomp>: y=Local(1) x=Cell(2)",
        ],
    );
}

#[test]
fn a_named_expression_in_a_comprehension_assigns_outside() {
    assert_names(
        "def f():\n return [[y := x for x in z] for z in 1], y",
        &[
            "f [y z x]: y=Local(0)",
            "<listcomp>: z=Local(1)",
            "<listcomp>: x=Local(2) y=Local(0)",
        ],
    );
    assert_names(
        "def f():\n global y\n return [y := x for x in z]",
        &[
            "f [x]: y=Global z=Global",
            "<listcomp>: x=Local(0) y=Global",
        ],
    );
    assert_names("[y := x for x in z]", &["<listcomp>: x=Local(0) y=Global"]);
    assert_names(
        "def f(y):\n def g():\n  nonlocal y\n  [y := x for x in 1]",
        &[
            "f [y g]: y=Cell(0) g=Local(1)",
            "g [x] free [y] from [0]: y=Cell(1)",
            "<listcomp>: x=Local(0) y=Cell(1)",
        ],
    );
    assert_names(
        "class C:\n f = lambda: [y := x for x in 1]",
        &[
            "C [.namespace]: f=ClassLocal",
            "<lambda> [y x]: y=Local(0)",
            "<listcomp>: x=Local(1) y=Local(0)",
        ],
    );
}

#[test]
fn a_generator_expression_is_a_function() {
    assert_names(
        "def f(x):\n return (x + y for y in x)",
        &[
            "f [x]: x=Cell(0)",
            "<genexpr> [.0 y] free [x] from [0]: .0=Local(0) y=Local(1) x=Cell(2)",
        ],
    );
}

#[test]
fn defaults_decorators_and_annotations_belong_outside() {
    assert_names(
        "def f(a):\n @a\n def g(b: a = a, *, c = a) -> a: pass\n @a\n class C(a, k=a): pass\n lambda d=a: d",
        &[
            "f [a g C]: a=Local(0) g=Local(1) C=Local(2)",
            "g [b c]: b=Local(0) c=Local(1)",
            "C [.namespace]:",
            "<lambda> [d]: d=Local(0)",
        ],
    );
}

#[test]
fn private_names_are_mangled() {
    assert_names(
        "\
class _C:
    __a = 1
    def __f(self, __b, __c__):
        global __d
        __d = __b
        import __e.f, g as __h
        return lambda __i: __b
    class __D(__a):
        __a
        def f(self): __a
",
        &[
            "_C [.namespace]: _C__a=ClassLocal _C__f=ClassLocal _C__D=ClassLocal",
            "__f [self _C__b __c__ _C__e _C__h]: self=Local(0) _C__b=Cell(1) __c__=Local(2) \
             _C__d=Global _C__e=Local(3) _C__h=Local(4)",
            "<lambda> [_C__i] free [_C__b] from [1]: _C__i=Local(0) _C__b=Cell(1)",
            "__D [.namespace]: _D__a=ClassLocal f=ClassLocal",
            "f [self]: self=Local(0) _D__a=Global",
        ],
    );
    assert_names(
        "class __:\n __a = 1\n def f(self): __a",
        &[
            "__ [.namespace]: __a=ClassLocal f=ClassLocal",
            "f [self]: self=Local(0) __a=Global",
        ],
    );
}

/// Programs for the comparisons with `CPython`.
const PROGRAMS: &[&str] = &[
    "x = 1\ndef f(a, b=x): return a + b + x",
    "def f(a):\n def g(b):\n  def h(c): return a, b, c\n  return h\n return g",
    "def f(a):\n b = 1\n def g():\n  nonlocal a, b\n  a = b\n  def h():\n   global b\n   b = a\n return g",
    "def f(x):\n class A:\n  x = x\n  def g(self): return x, A, y\n y = 1\n class B(A):\n  x\n  y = y\n  def g(self): return super().g(), x",
    "class A:\n def f(self):\n  class B:\n   def g(s): return __class__, self\n   __class__\n  return super(), B\n class C:\n  __class__\n  def h(self): return lambda: super",
    "def f(x):\n return (x + y + z for y in x if y for z in y)",
    "def f(x):\n return (lambda: (y, x) for y in x), (y for y in (z for z in x))",
    "class A:\n x = 1\n y = (x for z in x)\n def f(self): return (super() for x in y)",
    "def f():\n return (y := x for x in z), y\n(a := b for b in c)",
    "def f():\n global a\n return (a := x for x in z)",
    "def f():\n x: y = 1\n (z): w\n import a.b as c, d.e\n try: pass\n except E as g: pass\n return lambda: (x, c, d, g)",
    "class _A:\n def __f(self, __x, *__y, __z=1, **__w):\n  return lambda: (__x, __y, __z, __w, __f, self.__v)",
    "class A:\n __a = 1\n class __B:\n  __b = 1\n  def f(self): nonlocal __class__; __class__ = __a, __b",
    "def f(x):\n match x:\n  case A(y, k=[z, *w]) if y: return lambda: (y, z, w)\n  case {1: u, **v}: return lambda: (u, v)\n  case 1 | 2 as t: return lambda: t",
    "def f():\n for i, (j, *k) in f:\n  with i as j, k as l.m: del i\n return lambda: (i, l)",
    "def f():\n print(f'{x} {y!r:{z}} {(lambda: x)}')\n x = y = z = 1",
    "def f(x):\n def x(x=x): x\n class y(x): x\n return x, y",
];

#[test]
fn scopes_are_those_of_cpython() {
    const SCRIPT: &str = r#"
import symtable, sys
scopes = {1: "local", 2: "global", 3: "global", 4: "free", 5: "cell"}
names = {"top": "<module>", "lambda": "<lambda>", "genexpr": "<genexpr>"}
def show(table, lines):
    kind = table.get_type()
    line = [names.get(table.get_name(), table.get_name())]
    for symbol in table.get_symbols():
        scope = scopes[symbol._Symbol__scope]
        if kind == "module":
            scope = "global"
        elif kind == "class" and symbol._Symbol__scope == 3:
            scope = "local"
        line.append(f"{symbol.get_name()}={scope}")
    lines.append(" ".join([line[0], *sorted(line[1:])]))
    for child in table.get_children():
        show(child, lines)
    return lines
results = []
for source in sys.stdin.buffer.read().decode().split("\0"):
    results.append("\n".join(show(symtable.symtable(source, "app.py", "exec"), [])))
sys.stdout.buffer.write("\0".join(results).encode())
"#;
    for (source, expected) in PROGRAMS.iter().zip(python(SCRIPT, PROGRAMS)) {
        let actual: Vec<_> = scopes(source).iter().map(like_symtable).collect();
        assert_eq!(actual.join("\n"), expected, "\n{source}");
    }
}

/// Describes a scope like the script above.
fn like_symtable(scope: &ScopeNames) -> String {
    let first_free = scope.locals.len();
    let mut names = BTreeSet::new();
    for (name, place) in &scope.places {
        let place = match place {
            Place::Local(_) | Place::ClassLocal => "local",
            Place::Cell(cell) if usize::from(*cell) < first_free => "cell",
            Place::Cell(_) | Place::ClassFree(_) => "free",
            Place::Global => "global",
        };
        names.insert(format!("{name}={place}"));
    }
    for name in &scope.free {
        // A class can have a name and also pass on a variable with this name.
        if !scope.places.iter().any(|(other, _)| other == name) {
            names.insert(format!("{name}=free"));
        }
    }
    let names: Vec<_> = std::iter::once(scope.name.clone()).chain(names).collect();
    names.join(" ")
}

/// In contrast to `symtable`, the code objects also show comprehensions, which
/// `CPython` runs inside the function around them.
#[test]
fn captured_names_are_those_of_cpython() {
    const SCRIPT: &str = r#"
import sys
def show(code, lines):
    lines.append(f"{code.co_name} {' '.join(code.co_freevars)} | {' '.join(sorted(code.co_cellvars))}")
    for constant in code.co_consts:
        if hasattr(constant, "co_name"):
            show(constant, lines)
    return lines
results = []
for source in sys.stdin.buffer.read().decode().split("\0"):
    results.append("\n".join(sorted(show(compile(source, "app.py", "exec"), []))))
sys.stdout.buffer.write("\0".join(results).encode())
"#;
    let mut sources = PROGRAMS.to_vec();
    sources.extend([
        "def f(x):\n return [lambda: (x, y) for y in x], [y for y in x]",
        "def f(x):\n return [[lambda: (x, y, z) for z in y] for y in x if x]",
        "def f(x):\n return [lambda: x for x in x], x",
        "def f(x):\n class A:\n  x = 1\n  y = [x for z in x]\n  z = [lambda: (x, z) for z in x]",
        "class A:\n def f(self): return [super() for x in y], [lambda: __class__ for x in y]",
        "class A:\n def f(self):\n  class B:\n   {__class__: 1 for x in y}",
        "def f():\n [y := x for x in z]\n [w := x for x in z]\n return lambda: y",
        "def f():\n return {(lambda: x): (lambda: y) for x in z for y in x}",
        "[lambda: (x, y) for x in z]\n[(x for y in x) for x in z]",
        "def f(x):\n return [(x + y for y in x) for z in x], {(y := 1) for z in x}",
    ]);
    for (source, expected) in sources.iter().zip(python(SCRIPT, &sources)) {
        let mut actual: Vec<_> = functions(&scopes(source));
        actual.sort();
        assert_eq!(actual.join("\n"), expected, "\n{source}");
    }
}

/// Describes the functions like the script above.
fn functions(scopes: &[ScopeNames]) -> Vec<String> {
    let mut result = Vec::new();
    for (index, function) in scopes.iter().enumerate() {
        if function.kind == ScopeKind::Comprehension {
            continue;
        }
        let mut cells = BTreeSet::new();
        for scope in scopes.iter().filter(|scope| scope.function == index) {
            for preparation in &scope.preparations {
                if let Preparation::NewCell(cell) | Preparation::WrapParameter(cell) = preparation {
                    cells.insert(function.locals.get(usize::from(*cell)).unwrap().clone());
                }
            }
        }
        let cells: Vec<_> = cells.into_iter().collect();
        let (free, cells) = (function.free.join(" "), cells.join(" "));
        result.push(format!("{} {free} | {cells}", function.name));
    }
    result
}

#[test]
fn registers_are_prepared() {
    use Preparation::{NewCell, Unset, WrapParameter};

    let preparations = |source: &str| -> Vec<_> {
        let scopes = scopes(source).into_iter().skip(1);
        scopes.map(|scope| scope.preparations).collect()
    };
    assert_eq!(
        preparations("def f(a, b, *c):\n d = 1\n lambda: (b, c, d)"),
        [vec![WrapParameter(1), WrapParameter(2), NewCell(3)], vec![]]
    );
    assert_eq!(
        preparations("class C:\n def f(self): super()"),
        [vec![NewCell(1)], vec![]]
    );
    assert_eq!(
        preparations("def f(x):\n [lambda: x for x in x]"),
        [vec![], vec![NewCell(1)], vec![]]
    );
    // A comprehension can read these before it assigns them.
    for (comprehension, expected) in [
        ("[x for x in y]", vec![]),
        ("[x for x, y in y]", vec![]),
        ("[x for x in y for x in x]", vec![]),
        ("[1 for x in y if z for z in x]", vec![Unset(1)]),
        ("[1 for x in y for z in z]", vec![Unset(1)]),
        ("[1 for y[x], x in y]", vec![Unset(0)]),
        ("[1 for y[[x for a in y]], x in y]", vec![Unset(0)]),
        ("[lambda: z for x in y for z in x]", vec![NewCell(1)]),
    ] {
        let source = format!("def f():\n {comprehension}");
        assert_eq!(preparations(&source)[1], expected, "{comprehension}");
    }
}

/// The programs are only wrong because of their names, so this also shows that
/// the names are checked before anything that Kringel does not support.
#[test]
fn syntax_errors_are_the_same_as_in_cpython() {
    const SCRIPT: &str = r#"
import sys, warnings
warnings.simplefilter("ignore")
results = []
for source in sys.stdin.buffer.read().decode().split("\0"):
    try:
        compile(source, "app.py", "exec")
        results.append("no error")
    except SyntaxError as error:
        results.append(f"line {error.lineno}: {type(error).__name__}: {error.msg}")
sys.stdout.buffer.write("\0".join(results).encode())
"#;
    for (source, expected) in WRONG_NAMES.iter().zip(python(SCRIPT, WRONG_NAMES)) {
        let actual = error(source);
        assert_eq!(actual.kind, CompileErrorKind::Syntax, "\n{source}");
        assert_eq!(describe(&actual), expected, "\n{source}");
    }
    for (source, expected) in CORRECT_NAMES.iter().zip(python(SCRIPT, CORRECT_NAMES)) {
        assert_eq!(expected, "no error", "\n{source}");
        scopes(source);
    }
}

const WRONG_NAMES: &[&str] = &[
    // `global` and `nonlocal`.
    "def f():\n global x\n nonlocal x",
    "def f():\n nonlocal x\n global x",
    "\nnonlocal x",
    "x = 1\nnonlocal x",
    "print(x)\nnonlocal x",
    "def f():\n global x\nnonlocal x",
    "def f():\n nonlocal x",
    "x = 1\ndef f():\n nonlocal x",
    "def f(x):\n nonlocal x",
    "def f(x):\n nonlocal x\n global x",
    "def g():\n x = 1\n def f():\n  x\n  nonlocal x",
    "def g():\n x = 1\n def f():\n  x = 2\n  nonlocal x",
    "def g():\n x = 1\n def f():\n  x: int\n  nonlocal x",
    "def g():\n x = 1\n def f():\n  nonlocal x\n  x: int = 1",
    "def f():\n x: int\n global x",
    "def f():\n x: int = 1\n x\n global x",
    "def f():\n global x\n x: int",
    "class C:\n global x\n x: int = 1",
    "class C:\n nonlocal x",
    "class C:\n x = 1\n def f(self):\n  nonlocal x",
    "def g():\n global x\n def f():\n  nonlocal x",
    "def g():\n x = 1\n def h():\n  global x\n  def f():\n   nonlocal x",
    "def f():\n nonlocal __class__",
    "class C:\n nonlocal __class__",
    "class C:\n def f(self):\n  nonlocal __x",
    "class C:\n def f(self):\n  __x\n  global __x",
    "class C:\n def f(self, __a):\n  global _C__a",
    "def f():\n super()\n global __class__",
    "def f():\n x: y\n global y",
    "def f():\n def g(x=y): pass\n global y",
    "def f():\n [y for x in y]\n global y",
    "def f():\n (x := 1)\n global x",
    "def f():\n [y := 1 for x in z]\n global y",
    "def f():\n with x as y: pass\n global y",
    "def f():\n import a as x\n x\n global x",
    "def f():\n del x\n global x",
    "def f():\n class x: pass\n global x",
    "def f():\n for x in y: pass\n global x",
    "def f():\n try: pass\n except E as x: pass\n finally:\n  global x",
    "def f():\n match x:\n  case {'a': 1, **y}: pass\n global y",
    "def f():\n x\n y\n global \\\n y, x",
    // Parameters.
    "class C:\n def f(self, __a, _C__a): pass",
    "class C:\n def f(self, _C__a, __a): pass",
    "def f(\n *a,\n a): pass",
    "def f(\n a, *, b,\n **a): pass",
    "lambda x, x: 1",
    // `:=` and comprehensions.
    "[x := 1 for x in y]",
    "[(x := 1) for y in z for x in w]",
    "[1 for y in z if (x := 1)\n for x in w]",
    "[y for y in (x := [1])]",
    "[y for z in w for y in\n (x := [1])]",
    "[y for y in (lambda: (x := 1))()]",
    "[[y for y in (x := 1)] for x in z]",
    "[[x := 1 for y in z]\n for x in w]",
    "[1 for x[(y := 1)] in z]",
    "[1 for y in z if (x := 1) for a[x] in w]",
    "(x := 1 for x in y)",
    "class C:\n [x := 1 for y in z]",
    "class C:\n [[x := 1 for y in z]\n for a in b]",
    "class C:\n [y for y in (x := 1)]",
    // Imports.
    "def f():\n from x import *",
    "class C:\n from x import *",
    // Two errors. `CPython` checks some of them only after the whole file.
    "return\ndef f(a, a): pass",
    "def f():\n nonlocal x\ndef g(a, a): pass",
    "def f():\n def g():\n  nonlocal a, b",
    "def f():\n def g():\n  nonlocal b\n  nonlocal a",
    "def f():\n def g():\n  def h():\n   nonlocal b\n  nonlocal a",
    "def f():\n def g():\n  print(b)\n  a = 1\n def h():\n  nonlocal b\n nonlocal a",
    "def f(a=(lambda b, b: 1)):\n x = 1\n global x",
    "@(lambda b, b: 1)\ndef f(a=\n (lambda c, c: 1)): pass",
    "@(lambda b, b: 1)\nclass C(\n (lambda c, c: 1)): pass",
    "def f(a: (lambda b, b: 1) =\n (lambda c, c: 1)): pass",
    "def f(*a: (lambda b, b: 1),\n d: (lambda c, c: 1)): pass",
    "def f(*a,\n b: (lambda b, b: 1),\n **c: (lambda c, c: 1)): pass",
    "def f(a) -> (lambda b, b: 1):\n x = 1\n global x",
    "{1: (lambda b, b: 1),\n (lambda c, c: 1): 1}",
    "{(lambda b, b: 1):\n (lambda c, c: 1) for a in d}",
    "[(lambda b, b: 1)\n for a in d\n if (lambda c, c: 1)]",
    "[1 for a in d for x[(lambda b, b: 1)] in\n (lambda c, c: 1)]",
    "[1 for x[(lambda b, b: 1)] in\n (lambda c, c: 1)]",
    "x[lambda b, b: 1] = \\\n (lambda c, c: 1)",
    "x[lambda b, b: 1] += \\\n (lambda c, c: 1)",
    "for x[lambda b, b: 1] in \\\n (lambda c, c: 1): pass",
    "x[lambda b, b: 1]: \\\n (lambda c, c: 1) = \\\n (lambda d, d: 1)",
    "try: pass\nexcept (lambda b, b: 1): pass\nelse:\n (lambda c, c: 1)",
    "def f(__debug__, a, a): pass",
];

/// Names that look wrong but are not.
const CORRECT_NAMES: &[&str] = &[
    "global x\nx: int = 1",
    "x = 1\ndef f():\n global x, y, x",
    "def f():\n global x\n (x): int",
    "def f():\n import a.b\n global a",
    "def f():\n import a.b as c\n global c",
    "def f():\n lambda: x\n global x",
    "def f():\n [x for x in y]\n global x",
    "def f():\n [z for x in y]\n global z",
    "def f():\n (z for x in y)\n global z",
    "def f(x: y):\n global y",
    "def f():\n try: pass\n except: print(x)\n else:\n  global x",
    "def f():\n global y\n [y := 1 for x in z]",
    "def g():\n x = 1\n class C:\n  nonlocal x\n  x = 2",
    "class C:\n def f(self): nonlocal __class__",
    "class C:\n class D:\n  nonlocal __class__",
    "class C:\n f = lambda: [x := 1 for y in z]",
    "class C:\n [(lambda: (x := 1)) for y in z]",
    "[(lambda: (x := 1)) for x in y]",
    // The target only reads `x`.
    "[1 for a[x] in y if (x := 1)]",
];

/// Lowering does not support these yet, but the walk over the names reaches them.
#[test]
fn deeply_nested_scopes_fit_into_the_stack() {
    let mut blocks = String::new();
    for indent in 0..99 {
        let start = if indent % 2 == 0 {
            "def f(a):"
        } else {
            "class C:"
        };
        writeln!(blocks, "{:indent$}{start}", "").unwrap();
    }
    let indent = " ".repeat(99);
    let comprehensions = format!("{}a{}", "[".repeat(150), " for a in a]".repeat(150));
    let calls = format!("{}a{}", "f(lambda: ".repeat(190), ")".repeat(190));
    for expression in [&"lambda: ".repeat(490), "", &comprehensions, &calls] {
        let error = compile(&format!("{blocks}{indent}{expression}a\n"), "app.py").unwrap_err();
        assert_ne!(
            error.message, "expression is too deeply nested",
            "{expression}"
        );
    }
}
