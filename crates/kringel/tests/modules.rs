//! Module registration and execution through the public host API.
#![cfg(feature = "compiler")]

use kringel::{Engine, ErrorKind, Handle, HostError, Limit, Module, RunError, compile};
use std::fmt::Write;

#[test]
fn registration_checks_names_and_preserves_existing_bindings() {
    let mut pkg = Module::new("pkg");
    for name in [
        "",
        "__dict__",
        "__name__",
        "__doc__",
        "__package__",
        "__loader__",
        "__spec__",
    ] {
        assert!(matches!(
            pkg.value(name, 0),
            Err(HostError::Registration(_))
        ));
    }
    pkg.value("answer", 42).unwrap();
    assert!(matches!(
        pkg.value("answer", 99),
        Err(HostError::Registration(_))
    ));
    let mut vm = Engine::builder()
        .module(pkg)
        .module(Module::new("pkg.tools"))
        .collect_always(true)
        .build()
        .unwrap();
    for name in [
        "",
        ".bad",
        "pkg.",
        "pkg..bad",
        "pkg.__name__",
        "missing.child",
        "pkg",
        "pkg.tools",
    ] {
        assert!(
            matches!(
                vm.register(Module::new(name)),
                Err(HostError::Registration(_))
            ),
            "{name}"
        );
    }
    vm.run(
        &compile(
            "import pkg.tools\nassert pkg.answer == 42\nassert pkg.tools.__name__ == 'pkg.tools'",
            "pkg.py",
        )
        .unwrap(),
    )
    .unwrap();
    assert!(matches!(
        Engine::builder()
            .module(Module::new("pkg.child"))
            .module(Module::new("pkg"))
            .build(),
        Err(HostError::Registration(_))
    ));
}

#[test]
fn failed_conversion_does_not_publish_a_child_or_replace_an_attribute() {
    let mut other = Engine::builder().build();
    let foreign = other.register(Module::new("pkg")).unwrap();
    let mut pkg = Module::new("pkg");
    pkg.value("child", "previous").unwrap();
    let mut vm = Engine::builder()
        .collect_always(true)
        .module(pkg)
        .build()
        .unwrap();
    let mut child = Module::new("pkg.child");
    child.value("first", vec!["a", "b"]).unwrap();
    child.value("bad", vec![(foreign,)]).unwrap();
    assert!(matches!(vm.register(child), Err(HostError::InvalidHandle)));
    vm.collect().unwrap();
    vm.run(
        &compile(
            r"
import pkg
assert pkg.child == 'previous'
try:
    import pkg.child
except ModuleNotFoundError:
    pass
else:
    assert False
",
            "check.py",
        )
        .unwrap(),
    )
    .unwrap();
    let mut child = Module::new("pkg.child");
    child.value("items", vec![("answer", vec![42])]).unwrap();
    child.value("extra", vec!["x", "y"]).unwrap();
    vm.register(child).unwrap();
    vm.collect().unwrap();
    vm.run(
        &compile(
            "import pkg.child\nassert pkg.child.items == [('answer', [42])]",
            "retry.py",
        )
        .unwrap(),
    )
    .unwrap();
}

#[test]
fn retained_functions_follow_the_defining_dictionary_after_each_change() {
    let mut vm = Engine::builder().collect_always(true).build();
    let a = vm.register(Module::new("a")).unwrap();
    let b = vm.register(Module::new("b")).unwrap();
    let body = compile(
        r"
value = 1
class Reader:
    captured = value
    def read(self):
        return value
reader = Reader()
def read():
    try:
        return value
    except NameError:
        return -1
def change(n):
    global value
    value = n
def remove():
    global value
    del value
",
        "shared.py",
    )
    .unwrap();
    vm.run_in(&a, &body).unwrap();
    vm.run_in(&b, &body).unwrap();
    vm.run(
        &compile(
            r"
import a, b
value = 100
left = a.read
right = b.read
assert left.__module__ == 'a' and right.__module__ == 'b'
assert a.Reader.__module__ == 'a' and a.Reader.captured == 1
def lookup():
    return a.read()
assert lookup() == 1
",
            "main.py",
        )
        .unwrap(),
    )
    .unwrap();
    let left = vm.get("left").unwrap();
    let right = vm.get("right").unwrap();
    for (change, expected) in [
        ("a.value = 2\nassert a.reader.read() == 2", 2),
        ("a.__dict__.update({'value': 3})", 3),
        ("assert a.__dict__.pop('value') == 3", -1),
        ("a.change(4)\nassert a.value == 4", 4),
        ("a.remove()", -1),
        ("a.read = b.read\nassert lookup() == 1", -1),
        ("del a.read\nassert value == 100", -1),
    ] {
        vm.run(&compile(change, "change.py").unwrap()).unwrap();
        vm.collect().unwrap();
        assert_eq!(vm.call_handle::<i32>(&left, ()).unwrap(), expected);
        assert_eq!(vm.call_handle::<i32>(&right, ()).unwrap(), 1);
    }
    let Err(HostError::Run(RunError::Python(error))) = vm.call::<i32>("lookup", ()) else {
        panic!("deleted module attribute was cached")
    };
    assert_eq!(error.kind, Some(ErrorKind::AttributeError));
}

#[test]
fn globals_and_imports_survive_suspension_and_large_namespaces() {
    let mut vm = Engine::builder().collect_always(true).build();
    let pkg = vm.register(Module::new("pkg")).unwrap();
    let mut child = Module::new("pkg.child");
    child.value("n", 42).unwrap();
    vm.register(child).unwrap();
    let mut source = String::new();
    for n in 0..180 {
        writeln!(source, "item{n} = {n}").unwrap();
    }
    source.push_str(
        r"
def sequence():
    global item179, len
    import pkg.child
    len = 17
    yield item179 + len
    del len
    item179 += len([1, 2])
    from pkg.child import n
    yield item179 + n + pkg.child.n
    del item179
    del len
",
    );
    vm.run_in(&pkg, &compile(&source, "sequence.py").unwrap())
        .unwrap();
    vm.run(
        &compile(
            r"
import pkg
len = 99
it = pkg.sequence()
assert next(it) == 196
assert pkg.len == 17
pkg.item179 = 1
",
            "first.py",
        )
        .unwrap(),
    )
    .unwrap();
    vm.collect().unwrap();
    vm.run(
        &compile(
            r"
assert next(it) == 87
assert pkg.item179 == 3
assert len == 99
try:
    next(it)
except NameError:
    pass
else:
    assert False
assert 'item179' not in pkg.__dict__
",
            "resume.py",
        )
        .unwrap(),
    )
    .unwrap();
}

#[test]
fn only_valid_new_program_and_module_pairs_consume_a_slot() {
    let mut vm = Engine::builder().program_limit(2).build();
    let mut other = Engine::builder().build();
    let body = compile("\"doc\"\ncount += 1", "body.py").unwrap();
    let mut make = |name| {
        let mut module = Module::new(name);
        module.value("count", 0).unwrap();
        vm.register(module).unwrap()
    };
    let a = make("a");
    let b = make("b");
    let foreign = other.register(Module::new("a")).unwrap();
    let plain = vm.get("len").unwrap();
    assert!(matches!(
        vm.run_in(&foreign, &body),
        Err(HostError::InvalidHandle)
    ));
    assert!(matches!(
        vm.run_in(&plain, &body),
        Err(HostError::Registration(_))
    ));
    vm.run_in(&a, &body).unwrap();
    vm.run_in(&b, &body).unwrap();
    vm.run_in(&a.clone(), &body.clone()).unwrap();
    assert!(matches!(
        vm.run(&body),
        Err(RunError::Limit(Limit::Programs))
    ));
    assert!(matches!(
        vm.run_in(&a, &compile("count = 9", "other.py").unwrap()),
        Err(HostError::Run(RunError::Limit(Limit::Programs)))
    ));
}

#[test]
fn a_nested_eval_during_docstring_lookup_can_use_the_last_slot() {
    let mut vm = Engine::builder().program_limit(2).build();
    let module = vm.register(Module::new("tools")).unwrap();
    vm.run(
        &compile(
            r"
import tools
class Key:
    def __hash__(self):
        return hash('__doc__')
    def __eq__(self, other):
        global seen
        seen = eval('42')
        return False
tools.__dict__[Key()] = 1
def answer(): return seen
",
            "prepare.py",
        )
        .unwrap(),
    )
    .unwrap();
    let program = compile("'doc'\nx = 42", "module.py").unwrap();
    assert!(matches!(
        vm.run_in(&module, &program),
        Err(HostError::Run(RunError::Limit(Limit::Programs)))
    ));
    assert_eq!(vm.call::<i64>("answer", ()).unwrap(), 42);
}

#[test]
fn cache_hits_execute_the_body_and_restore_each_modules_docstring() {
    let body = compile("\"doc\"\ncount += 1", "body.py").unwrap();
    for start in [5, 25] {
        let mut vm = Engine::builder().collect_always(true).build();
        let mut module = Module::new("tools");
        module.value("count", start).unwrap();
        let handle = vm.register(module).unwrap();
        vm.run_in(&handle, &body).unwrap();
        let check = compile(
            r"
import tools
del tools.__doc__
def check():
    return tools.__doc__, tools.count
",
            "check.py",
        )
        .unwrap();
        vm.run(&check).unwrap();
        let alias: Handle = vm.get("tools").unwrap();
        vm.run_in(&alias, &body).unwrap();
        assert_eq!(
            vm.call::<(String, i32)>("check", ()).unwrap(),
            ("doc".into(), start + 2)
        );
    }
}
