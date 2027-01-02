//! Rust callbacks called from Python, with collection forced at each safe point.

#![cfg(feature = "compiler")]

use kringel::{
    CallbackError, Context, EmptyTuple, Engine, ErrorKind, Handle, HostError, Module, RunError,
    compile,
};

#[test]
fn callbacks_bind_names_and_check_types_in_both_directions() {
    let mut tools = Module::new("tools");
    tools
        .function("upper", |text: String| text.to_uppercase())
        .unwrap();
    tools.function("empty", || EmptyTuple).unwrap();
    tools.function("none", |_: EmptyTuple| ()).unwrap();
    tools.function("pair", |a: i32, b: i32| (a, b)).unwrap();
    tools
        .function("three", |(): (), _: EmptyTuple, v: u32| v)
        .unwrap();
    let mut names = ["a", "b", "c", "d"];
    tools
        .try_function(
            "four",
            &names,
            |_: &mut Context<'_>, a: u8, b: String, c: bool, d: f64| Ok((a, b, c, d)),
        )
        .unwrap();
    names.reverse();
    let mut vm = Engine::builder()
        .collect_always(true)
        .module(tools)
        .build()
        .unwrap();
    vm.run(
        &compile(
            r"
import tools
assert callable(tools.upper)
assert tools.upper.__name__ == tools.upper.__qualname__ == 'upper'
assert tools.upper.__module__ == 'tools'
assert tools.upper('café') == 'CAFÉ'
assert tools.upper.__call__('x') == 'X'
assert tools.empty() == ()
assert tools.none(()) is None
assert tools.pair(2, 3) == (2, 3)
assert tools.three(None, (), 7) == 7
assert tools.four(1, d=1.5, b='x', c=True) == (1, 'x', True, 1.5)
assert tools.four(1, **{'d': 1.5, 'c': True, 'b': 'x'}) == (1, 'x', True, 1.5)
for bad in [
    lambda: tools.upper(text='x'),
    lambda: tools.four(1, 'x', True, 1.0, a=2),
    lambda: tools.four(1, 'x', True, e=1.0),
    lambda: tools.four(1, 'x', True),
    lambda: tools.four(1, 'x', True, 1.0, None),
    lambda: tools.four(True, 'x', True, 1.0),
    lambda: tools.none(None),
]:
    try:
        bad()
    except TypeError:
        pass
    else:
        raise AssertionError('missing TypeError')
try:
    tools.four(256, 'x', True, 1.0)
except OverflowError:
    pass
else:
    raise AssertionError('missing OverflowError')
",
            "bind.py",
        )
        .unwrap(),
    )
    .unwrap();
}

#[test]
fn parameter_validation_precedes_registration() {
    let mut module = Module::new("tools");
    for names in [&["one"][..], &["x", "x"], &["", "x"]] {
        let result =
            module.try_function("f", names, |_: &mut Context<'_>, a: i64, b: i64| Ok((a, b)));
        assert!(matches!(result, Err(HostError::Registration(_))));
    }
    module.function("f", || ()).unwrap();
    assert!(module.function("f", || ()).is_err());
    assert!(module.value("f", 42).is_err());
}

#[test]
fn nested_calls_preserve_the_exception_and_never_format_it_in_rust() {
    let mut tools = Module::new("tools");
    tools
        .try_function("again", &["x"], |ctx: &mut Context<'_>, x: i64| {
            let result: i64 = ctx.call("double", (x,))?;
            Ok(result)
        })
        .unwrap();
    tools
        .try_function("relay", &["f"], |ctx: &mut Context<'_>, f: Handle| {
            ctx.call_handle::<()>(&f, ())
        })
        .unwrap();
    let mut vm = Engine::builder()
        .collect_always(true)
        .module(tools)
        .build()
        .unwrap();
    let stored = compile(
        r"
import tools
formatted = []
class Problem(Exception):
    def __str__(self):
        formatted.append(1)
        return 'unexpected formatting'
def double(x):
    return x * 2
problem = Problem()
cause = ValueError('cause')
def inner():
    raise problem from cause
def outer():
    try:
        raise LookupError('outer')
    except LookupError as active:
        try:
            tools.relay(inner)
        except Problem as caught:
            assert caught is problem
            assert caught.__context__ is active
            assert caught.__cause__ is cause
            assert caught.__traceback__ is not None
            assert formatted == []
        else:
            raise AssertionError('exception disappeared')
        try:
            raise
        except LookupError as again:
            assert again is active
    return tools.again(21)
",
        "nested.py",
    )
    .unwrap()
    .to_bytes();
    vm.run(&kringel::load(&stored).unwrap()).unwrap();
    assert_eq!(vm.call::<i64>("outer", ()).unwrap(), 42);
    assert_eq!(vm.call::<i64>("double", (3,)).unwrap(), 6);
}

#[test]
fn explicit_errors_are_python_exceptions() {
    let mut tools = Module::new("tools");
    tools
        .try_function(
            "fail",
            &[],
            |_: &mut Context<'_>| -> Result<(), CallbackError> {
                Err(CallbackError::runtime_error("from Rust"))
            },
        )
        .unwrap();
    let mut engine = Engine::builder().module(tools).build().unwrap();
    let code = compile("from tools import fail\nfail()", "fail.py").unwrap();
    let Err(RunError::Python(error)) = engine.run(&code) else {
        panic!("expected RuntimeError")
    };
    assert_eq!(error.kind, Some(ErrorKind::RuntimeError));
    assert_eq!(error.message, "from Rust");
    assert_eq!(error.traceback.last().unwrap().line, 2);
    assert!(matches!(
        engine.call::<()>("fail", ()),
        Err(HostError::Run(RunError::Python(_)))
    ));
}

#[test]
fn alternating_calls_hit_the_stack_guard_before_the_thread_runs_out_of_space() {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let mut tools = Module::new("tools");
            for index in 0..1024 {
                tools
                    .try_function(&format!("f{index}"), &[], move |ctx: &mut Context<'_>| {
                        ctx.call::<()>("again", (index + 1,))
                    })
                    .unwrap();
            }
            let mut engine = Engine::builder()
                .rust_stack_limit(128 * 1024)
                .module(tools)
                .build()
                .unwrap();
            let code = compile(
                "import tools\ndef again(i): return getattr(tools, 'f' + str(i))()",
                "stack.py",
            )
            .unwrap();
            engine.run(&code).unwrap();
            let Err(HostError::Run(RunError::Python(error))) = engine.call::<()>("again", (0,))
            else {
                panic!("expected RecursionError");
            };
            assert_eq!(error.kind, Some(ErrorKind::RecursionError));
            assert!(error.traceback.len() > 1);
            assert_eq!(engine.call::<usize>("len", ("hi",)).unwrap(), 2);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_rust_callback_cannot_suppress_a_nested_stop() {
    let mut engine = Engine::builder().build();
    let stop = engine.stop_handle();
    let mut tools = Module::new("tools");
    tools.function("stop", move || stop.stop()).unwrap();
    tools
        .try_function("ignore", &[], |ctx: &mut Context<'_>| {
            let _ = ctx.call::<()>("inner", ());
            assert!(ctx.check_stop().is_err());
            assert!(ctx.call::<()>("record", ()).is_err());
            Ok(())
        })
        .unwrap();
    engine.register(tools).unwrap();
    let code = compile(
        r"
import tools
calls = []
def record():
    calls.append(1)
def inner():
    try:
        tools.stop()
    except:
        record()
    finally:
        record()
def count():
    return len(calls)
tools.ignore()
record()
",
        "stop.py",
    )
    .unwrap();
    assert_eq!(engine.run(&code), Err(RunError::Stopped));
    assert_eq!(engine.call::<usize>("count", ()).unwrap(), 0);
}

#[test]
fn replacing_a_module_callback_preserves_each_functions_defining_module() {
    let mut tools = Module::new("tools");
    tools
        .function("transform", |n: i64| n.saturating_mul(2))
        .unwrap();
    tools
        .try_function(
            "apply",
            &["f", "n"],
            |ctx: &mut Context<'_>, f: Handle, n: i64| ctx.call_handle::<i64>(&f, (n,)),
        )
        .unwrap();
    let mut engine = Engine::builder().collect_always(true).build();
    let module = engine.register(tools).unwrap();
    let body = compile("offset = 3\ndef local(n): return n + offset", "tools.py").unwrap();
    engine.run_in(&module, &body).unwrap();
    let code = compile(
        r"
import tools
offset = 100
original = tools.transform
assert original.__module__ == tools.local.__module__ == 'tools'
def use(n):
    return tools.transform(n)
assert use.__module__ == '__main__'
for i in range(10):
    assert use(4) == 8
tools.transform = tools.local
assert use(4) == 7
tools.__dict__.update({'offset': 10})
assert tools.apply(tools.local, 4) == 14
assert use(4) == 14
del tools.transform
try:
    use(4)
except AttributeError:
    pass
else:
    raise AssertionError('cached a removed callback')
assert tools.apply(original, 4) == 8
tools.transform = original
assert use(4) == 8
",
        "main.py",
    )
    .unwrap();
    engine.run(&code).unwrap();
    let saved = engine.get("original").unwrap();
    engine.collect().unwrap();
    assert_eq!(engine.call_handle::<i64>(&saved, (4,)).unwrap(), 8);
}
