//! Exercise Python compilation through the public host API.

use kringel::{Engine, HostError, RunError};

#[cfg(not(feature = "compiler"))]
#[test]
fn the_standalone_engine_reports_how_to_enable_the_compiler() {
    let mut engine = Engine::builder().build();
    for result in [
        engine.call::<()>("compile", ("42", "input.py", "eval")),
        engine.call::<()>("eval", ("42",)),
        engine.call::<()>("exec", ("x = 42",)),
    ] {
        let Err(HostError::Run(RunError::Python(error))) = result else {
            panic!("expected Python error, got {result:?}");
        };
        assert_eq!(error.type_name, "RuntimeError");
        assert!(error.message.contains("compiler"));
    }
}

#[cfg(feature = "compiler")]
mod enabled {
    use super::*;
    use kringel::{Limit, compile};

    fn check(source: &str) -> Result<(), Box<dyn std::error::Error>> {
        let program = compile(source, "host.py")?;
        for collect in [false, true] {
            let mut engine = Engine::builder()
                .collect_always(collect)
                .memory_limit(8 << 20)
                .build()?;
            engine.run(&program)?;
            engine.collect()?;
            engine.close()?;
        }
        Ok(())
    }

    #[test]
    fn code_reuse_preserves_scope_and_does_not_repeat_compilation() {
        check(
            r"
answer = 99
code = compile('answer + 1', 'calc.py', 'eval')
assert type(code).__name__ == 'code'
assert code.co_filename == 'calc.py'
assert code.co_name == '<module>'
assert eval(code) == 100
assert eval(code, {'answer': 1}) == 2
assert eval(code, {'answer': 40}, {'answer': 41}) == 42
assert eval('  \t40 + 2') == 42
assert exec(code) is None
assert eval(compile('x = 42', 'one.py', 'exec')) is None
assert x == 42
assert eval(b'6 * 7') == 42
",
        )
        .unwrap();
    }

    #[test]
    fn globals_and_locals_survive_nested_execution_and_collection() {
        check(
            r"
g = {'value': 11, '__name__': 'outer'}
local = {'value': 23}
exec('seen = value\ndef read(): return value\nglobal changed\nchanged = 32', g, local)
assert local['seen'] == 23
assert g['changed'] == 32 and 'changed' not in local
assert '__builtins__' in g
read = local['read']
del local['read']
assert read.__module__ == 'outer'
g['value'] = 42
del g
assert read() == 42
assert eval('len([0, 1])', {}) == 2
try:
    eval('len([])', {'__builtins__': {}})
except NameError:
    pass
else:
    assert False
",
        )
        .unwrap();
    }

    #[test]
    fn implicit_locals_refresh_cells_and_keep_names_across_suspension() {
        check(
            r"
def outer(base):
    def inner(n):
        captured = base
        exec('bonus = n + base')
        assert eval('bonus + captured') == n + base + captured
        n = n + 1
        return eval('n + base')
    return inner
assert outer(20)(21) == 42
class A:
    x = 20
    exec('y = x + 1')
    z = eval('x + y')
assert A.z == 41
def gen():
    x = 21
    exec('extra = x')
    yield x
    yield eval('x + extra')
assert list(gen()) == [21, 42]
",
        )
        .unwrap();
    }

    #[test]
    fn names_are_shadowable_and_exceptions_return_to_the_caller() {
        check(
            r#"
def f(eval, exec, compile): return eval + exec + compile
assert f(1, 2, 3) == 6
try:
    exec("raise ValueError('bad')")
except ValueError as exc:
    assert str(exc) == 'bad'
assert eval("eval('42')") == 42
"#,
        )
        .unwrap();
    }

    #[test]
    fn a_rejected_eval_keeps_suspended_generators_alive() {
        let code = compile(
            "def gen():\n    yield 1\n    yield 2\ng = gen()\nassert next(g) == 1\n\
             def rejected(): return eval('1')\ndef again(): return next(g)",
            "suspended.py",
        )
        .unwrap();
        let mut engine = Engine::builder().program_limit(1).build();
        engine.run(&code).unwrap();
        assert!(matches!(
            engine.call::<i64>("rejected", ()),
            Err(HostError::Run(RunError::Limit(Limit::Programs)))
        ));
        assert_eq!(engine.call::<i64>("again", ()).unwrap(), 2);
    }

    #[test]
    fn dynamic_code_obeys_the_outer_limits() {
        let program = compile(
            "def work(): exec('while True: pass')\ndef ok(): return 42",
            "loop.py",
        )
        .unwrap();
        let mut engine = Engine::builder().step_limit(500).build().unwrap();
        engine.run(&program).unwrap();
        assert!(matches!(
            engine.call::<()>("work", ()),
            Err(HostError::Run(RunError::Limit(Limit::Steps)))
        ));
        assert_eq!(engine.call::<i64>("ok", ()).unwrap(), 42);
    }
}
