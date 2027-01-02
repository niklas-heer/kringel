//! Exercise the embedding API through the public crate with collection forced.

#![cfg(feature = "compiler")]

use kringel::{Engine, ErrorKind, Handle, HostError, RunError, compile};

const SOURCE: &str = r#"
calls = 0

def greet(name, /, end="!", *, marks=None):
    global calls
    calls += 1
    if marks is not None:
        end = "".join(marks)
    return calls, name + end

def fail():
    try:
        raise ValueError("first")
    except ValueError as error:
        raise LookupError("second") from error

class Adder:
    def __init__(self, value):
        self.value = value

    def add(self, n):
        return self.value + n

    __call__ = add

    @property
    def missing(self):
        raise KeyError("missing")

def method(obj):
    return obj.add

def read(obj):
    return obj.missing

def identity(value):
    return value
"#;

#[expect(clippy::unwrap_used, reason = "a broken fixture must fail the test")]
fn engine() -> Engine {
    let mut vm = Engine::builder().collect_always(true).build();
    vm.run(&compile(SOURCE, "calls.py").unwrap()).unwrap();
    vm
}

#[test]
fn arguments_and_results_survive_collection_and_global_replacement() {
    let mut vm = engine();
    let greet = vm.get("greet").unwrap();
    let first: (u64, String) = vm.call("greet", ("Ada",)).unwrap();
    assert_eq!(first, (1, "Ada!".into()));
    vm.run(&compile("greet = None", "change.py").unwrap())
        .unwrap();
    vm.collect().unwrap();
    let second: (u64, String) = vm
        .call_handle_kw(&greet, ("Zoe",), [("marks", vec!["!", "?"])])
        .unwrap();
    assert_eq!(second, (2, "Zoe!?".into()));
    let failed: Result<(), _> = vm.call("greet", ("Ada",));
    assert!(matches!(failed, Err(HostError::Run(RunError::Python(_)))));
    let reply: (u64, String) = vm.call_handle(&greet, ("Ada", ".")).unwrap();
    assert_eq!(reply, (3, "Ada.".into()));
}

#[test]
fn callables_and_descriptors_use_their_python_protocols() {
    let mut vm = engine();
    let adder: Handle = vm.call("Adder", (40,)).unwrap();
    let method: Handle = vm.call("method", (adder.clone(),)).unwrap();
    vm.collect().unwrap();
    let answer: i64 = vm.call_handle(&adder, (2,)).unwrap();
    assert_eq!(answer, 42);
    let read: Result<Handle, _> = vm.call("read", (adder,));
    let Err(HostError::Run(RunError::Python(error))) = read else {
        panic!("expected an error from the descriptor");
    };
    assert_eq!(error.kind, Some(ErrorKind::KeyError));
    assert_eq!(error.traceback.last().unwrap().function, "missing");
    std::thread::spawn(move || {
        vm.collect().unwrap();
        let reply: i64 = vm.call_handle(&method, (3,)).unwrap();
        assert_eq!(reply, 43);
        vm.close().unwrap();
    })
    .join()
    .unwrap();
}

#[test]
fn argument_errors_and_stops_leave_the_next_call_usable() {
    let mut vm = engine();
    let wrong: Result<(), _> = vm.call_kw("greet", (), [("name", "Ada")]);
    let Err(HostError::Run(RunError::Python(error))) = wrong else {
        panic!("expected a Python argument error");
    };
    assert_eq!(error.kind, Some(ErrorKind::TypeError));
    let duplicate: Result<(), _> = vm.call_kw("greet", ("Ada",), [("end", "?"), ("end", ".")]);
    assert!(matches!(duplicate, Err(HostError::DuplicateKeyword(_))));
    vm.stop_handle().stop();
    let stopped: Result<(), _> = vm.call("greet", ("Ada",));
    assert!(matches!(stopped, Err(HostError::Run(RunError::Stopped))));
    let reply: (u64, String) = vm.call_kw("greet", ("Ada",), [("end", ".")]).unwrap();
    assert_eq!(reply, (1, "Ada.".into()));
}

#[test]
fn errors_preserve_the_chain_and_reject_foreign_handles() {
    let mut vm = engine();
    let fail: Result<(), _> = vm.call("fail", ());
    let Err(HostError::Run(RunError::Python(error))) = fail else {
        panic!("expected a Python exception");
    };
    assert_eq!(error.kind, Some(ErrorKind::LookupError));
    assert_eq!(error.message, "second");
    assert_eq!(error.traceback.last().unwrap().file, "calls.py");
    assert_eq!(error.chain.first().unwrap().message, "first");
    let foreign = engine().get("identity").unwrap();
    let direct: Result<(), _> = vm.call_handle(&foreign, ((),));
    assert!(matches!(direct, Err(HostError::InvalidHandle)));
    let nested: Result<(), _> = vm.call("identity", (vec![(foreign,)],));
    assert!(matches!(nested, Err(HostError::InvalidHandle)));
    let identity: i64 = vm.call("identity", (42,)).unwrap();
    assert_eq!(identity, 42);
}

#[test]
fn conversion_errors_identify_the_keyword_and_nested_result() {
    let mut vm = engine();
    let repeated = [("a", 1), ("a", 2)];
    let bad: Result<(), _> = vm.call_kw("greet", ("Ada",), [("marks", repeated)]);
    let Err(HostError::Conversion(error)) = bad else {
        panic!("expected duplicate dictionary keys");
    };
    assert_eq!(error.path(), "marks[1].key");

    let result: Result<Vec<(Handle, u8)>, _> = vm.call("identity", (vec![("a", 1), ("b", 256)],));
    let Err(HostError::Conversion(error)) = result else {
        panic!("expected an integer overflow");
    };
    assert!(error.is_overflow());
    assert_eq!(error.path(), "[1][1]");
    vm.collect().unwrap();
    let reply: (u64, String) = vm.call("greet", ("Ada",)).unwrap();
    assert_eq!(reply, (1, "Ada!".into()));
}

#[test]
fn a_stop_while_building_arguments_prevents_dispatch() {
    let mut vm = engine();
    let stop = vm.stop_handle();
    let keywords = std::iter::once_with(|| {
        stop.stop();
        ("end", ".")
    });
    let result: Result<(), _> = vm.call_kw("greet", ("Ada",), keywords);
    assert!(matches!(result, Err(HostError::Run(RunError::Stopped))));
    let reply: (u64, String) = vm.call("greet", ("Ada",)).unwrap();
    assert_eq!(reply, (1, "Ada!".into()));
}
