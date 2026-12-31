//! Checks the instructions for functions, closures, decorators and `lambda`.
//!
//! `compile` also runs the verifier on every program here.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

mod common;
mod listing;

use common::{describe, error, python};
use kringel_bytecode::Op;
use kringel_compiler::{CompileErrorKind, compile};
use listing::{assert_instructions, function, program};

/// Prints the `SyntaxError` for each source.
const ERRORS: &str = r#"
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

/// Prints the doc string of `f` for each source.
const DOC_STRINGS: &str = r#"
import sys, warnings
warnings.simplefilter("ignore")
results = []
for source in sys.stdin.buffer.read().decode().split("\0"):
    names = {}
    exec(source, names)
    text = names["f"].__doc__
    results.append("no doc string" if text is None else text)
sys.stdout.buffer.write("\0".join(results).encode())
"#;

/// Prints the line in the module body that fails.
const FAILING_LINES: &str = r#"
import sys, traceback, warnings
warnings.simplefilter("ignore")
results = []
for source in sys.stdin.buffer.read().decode().split("\0"):
    try:
        exec(compile(source, "app.py", "exec"), {})
        results.append("no error")
    except Exception as error:
        results.append(str(traceback.extract_tb(error.__traceback__)[1].lineno))
sys.stdout.buffer.write("\0".join(results).encode())
"#;

#[test]
fn a_function_is_written_straight_to_its_variable() {
    assert_instructions(
        "def f(): pass",
        "<module>",
        &["MakeFunction 0 f", "StoreGlobal 0 f"],
    );
    assert_instructions("def f(a):\n def g(): pass\n g", "f", &["MakeFunction 1 g"]);
}

#[test]
fn functions_have_the_name_and_parameters_of_the_source() {
    let program = program(
        "class A:\n def f(self, a, /, b, *c, d, e, **g):\n  def h(): pass\nlambda x, *y: x",
    );
    let f = function(&program, "f");
    assert_eq!(f.qualified_name, "A.f");
    assert_eq!((f.positional_only, f.positional, f.keyword_only), (2, 3, 2));
    assert_eq!((f.has_rest, f.has_keywords), (true, true));
    assert_eq!(f.locals, ["self", "a", "b", "d", "e", "c", "g", "h"]);
    assert_eq!(function(&program, "h").qualified_name, "A.f.<locals>.h");
    let lambda = function(&program, "<lambda>");
    assert_eq!((lambda.positional, lambda.has_rest), (1, true));
}

#[test]
fn default_values_are_stored_before_the_annotations() {
    // The order is that of CPython. It evaluates the annotations of parameters
    // before `/` after those of the others.
    assert_instructions(
        "def f(p: P1 = D1, /, a: A1 = D2, *r: R, k: K1 = D3, m, n=D4, **w: W) -> E: pass",
        "<module>",
        &[
            "LoadGlobal 1 D1",
            "LoadGlobal 2 D2",
            "BuildTuple 1 1 2",
            "LoadConst 2 \"k\"",
            "LoadGlobal 3 D3",
            "LoadConst 4 \"n\"",
            "LoadGlobal 5 D4",
            "BuildDict 2 2 2",
            "LoadConst 3 \"a\"",
            "LoadGlobal 4 A1",
            "LoadConst 5 \"p\"",
            "LoadGlobal 6 P1",
            "LoadConst 7 \"r\"",
            "LoadGlobal 8 R",
            "LoadConst 9 \"k\"",
            "LoadGlobal 10 K1",
            "LoadConst 11 \"w\"",
            "LoadGlobal 12 W",
            "LoadConst 13 \"return\"",
            "LoadGlobal 14 E",
            "BuildDict 3 3 6",
            "MakeFunction 0 f",
            "SetDefaults 0 1",
            "SetKeywordDefaults 0 2",
            "SetAnnotations 0 3",
            "StoreGlobal 0 f",
        ],
    );
}

#[test]
fn a_default_value_can_read_the_old_value_of_the_name() {
    assert_instructions(
        "def f(g):\n def g(a=g): pass",
        "f",
        &[
            "Move 1 0",
            "BuildTuple 1 1 1",
            "MakeFunction 0 g",
            "SetDefaults 0 1",
        ],
    );
}

#[test]
fn an_annotation_with_a_star_takes_the_only_item() {
    assert_instructions(
        "def f(*a: *T): pass",
        "<module>",
        &[
            "LoadConst 1 \"a\"",
            "LoadGlobal 2 T",
            "Unpack 2 2 1",
            "BuildDict 1 1 1",
            "MakeFunction 0 f",
            "SetAnnotations 0 1",
            "StoreGlobal 0 f",
        ],
    );
}

#[test]
fn private_names_of_parameters_are_mangled() {
    assert_instructions(
        "class C:\n def f(__a: __b, *, __k: __l = __d): pass",
        "C",
        &[
            "LoadNamespace 1 __name__",
            "JumpIfSet 1 1",
            "LoadGlobal 1 __name__",
            "StoreNamespace 1 __module__",
            "LoadConst 1 \"C\"",
            "StoreNamespace 1 __qualname__",
            "LoadConst 2 \"_C__k\"",
            "LoadNamespace 3 _C__d",
            "JumpIfSet 3 1",
            "LoadGlobal 3 _C__d",
            "BuildDict 2 2 1",
            "LoadConst 3 \"_C__a\"",
            "LoadNamespace 4 _C__b",
            "JumpIfSet 4 1",
            "LoadGlobal 4 _C__b",
            "LoadConst 5 \"_C__k\"",
            "LoadNamespace 6 _C__l",
            "JumpIfSet 6 1",
            "LoadGlobal 6 _C__l",
            "BuildDict 3 3 2",
            "MakeFunction 1 f",
            "SetKeywordDefaults 1 2",
            "SetAnnotations 1 3",
            "StoreNamespace 1 f",
        ],
    );
}

#[test]
fn decorators_are_read_from_the_top_and_called_from_the_bottom() {
    assert_instructions(
        "@a\n@b(c)\ndef f(x=d): pass",
        "<module>",
        &[
            "LoadGlobal 0 a",
            "LoadGlobal 1 b",
            "LoadGlobal 2 c",
            "Call 1 1 1",
            "LoadGlobal 3 d",
            "BuildTuple 3 3 1",
            "MakeFunction 2 f",
            "SetDefaults 2 3",
            "Call 1 1 1",
            "Call 0 0 1",
            "StoreGlobal 0 f",
        ],
    );
    // The variable keeps its old value until the last decorator returns.
    assert_instructions(
        "def f(a, g):\n @a\n def g(): pass",
        "f",
        &["Move 2 0", "MakeFunction 3 g", "Call 2 2 1", "Move 1 2"],
    );
}

#[test]
fn a_closure_gets_neighbouring_registers() {
    // One cell, and cells that are neighbours already.
    assert_instructions(
        "def f(a, b):\n def g(): a\n def h(): a(b)",
        "f",
        &[
            "MakeCell 0 1",
            "MakeCell 1 1",
            "MakeFunction 2 g",
            "SetClosure 2 0 1",
            "MakeFunction 3 h",
            "SetClosure 3 0 2",
        ],
    );
    // The free names are sorted, so these are in the wrong order.
    assert_instructions(
        "def f(b, a):\n def g(): a(b)",
        "f",
        &[
            "MakeCell 0 1",
            "MakeCell 1 1",
            "MakeFunction 2 g",
            "Move 3 1",
            "Move 4 0",
            "SetClosure 2 3 2",
        ],
    );
}

#[test]
fn a_function_can_capture_itself() {
    assert_instructions(
        "def f():\n def g(): g",
        "f",
        &[
            "MakeCell 0 0",
            "MakeFunction 1 g",
            "SetClosure 1 0 1",
            "StoreCell 0 1",
        ],
    );
}

#[test]
fn functions_in_between_pass_a_cell_on() {
    let source = "def f(a):\n def g():\n  return lambda: a";
    assert_instructions(
        source,
        "g",
        &["MakeFunction 1 <lambda>", "SetClosure 1 0 1", "Return 1"],
    );
    assert_eq!(function(&program(source), "g").free, ["a"]);
}

#[test]
fn a_lambda_returns_its_expression() {
    assert_instructions("x = lambda a, *b, c=1: a", "<lambda>", &["Return 0"]);
    assert_instructions(
        "x = lambda a, *b, c=1: a",
        "<module>",
        &[
            "LoadConst 1 \"c\"",
            "LoadInt 2 1",
            "BuildDict 1 1 1",
            "MakeFunction 0 <lambda>",
            "SetKeywordDefaults 0 1",
            "StoreGlobal 0 x",
        ],
    );
    // Both sides of a condition return on their own.
    assert_instructions(
        "x = lambda a, b: a if b else 1",
        "<lambda>",
        &["JumpIfFalse 1 1", "Return 0", "LoadInt 2 1", "Return 2"],
    );
    // The default value is the old `x`.
    assert_instructions(
        "def f(x):\n x = lambda a=x: a",
        "f",
        &[
            "Move 1 0",
            "BuildTuple 1 1 1",
            "MakeFunction 0 <lambda>",
            "SetDefaults 0 1",
        ],
    );
}

#[test]
fn a_lambda_keeps_the_arguments_before_it() {
    assert_instructions(
        "def f(b, a):\n f(1, lambda x=2: a(b), 3)",
        "f",
        &[
            "MakeCell 0 1",
            "MakeCell 1 1",
            "LoadGlobal 2 f",
            "LoadInt 3 1",
            "LoadInt 5 2",
            "BuildTuple 5 5 1",
            "MakeFunction 4 <lambda>",
            "SetDefaults 4 5",
            "Move 6 1",
            "Move 7 0",
            "SetClosure 4 6 2",
            "LoadInt 5 3",
            "Call 2 2 3",
        ],
    );
}

#[test]
fn code_after_a_return_still_gets_its_functions() {
    let program = program("def f():\n return\n @a\n def g(b=1): pass\n lambda: 1\n [x for x in b]");
    assert_eq!(program.functions.len(), 4);
    assert_eq!(function(&program, "f").instructions.len(), 2);
}

#[test]
fn doc_strings_are_those_of_cpython() {
    let sources = [
        "def f(): 'a'",
        "def f():\n 'a' \"b\"\n 'c'",
        "def f():\n (\n  '''a\n    b'''\n )",
        "def f(): r'\\n'",
        "def f(): u'a'",
        "def f():\n pass\n 'a'",
        "def f(): b'a'",
        "def f(): f'a'",
        "def f(): 'a' f'b'",
        "def f(): 'a' + 'b'",
        "def f(): 'a', 'b'",
        "def f(): return 'a'",
        "def f(): 1",
        "def f(): ''",
        "f = lambda: 'a'",
    ];
    for (source, expected) in sources.iter().zip(python(DOC_STRINGS, &sources)) {
        let doc = match compile(source, "app.py") {
            Ok(program) => program.program().functions[1].doc.clone(),
            // Any other expression at the start is an ordinary statement.
            Err(error) if error.kind == CompileErrorKind::Unsupported => None,
            Err(error) => panic!("{error}"),
        };
        let doc = doc.unwrap_or_else(|| "no doc string".to_owned());
        assert_eq!(doc, expected, "{source}");
    }
}

#[test]
fn a_module_has_a_doc_string_too() {
    assert_eq!(program("'a'\n'b'").functions[0].doc.as_deref(), Some("a"));
    assert_eq!(program("x = 1\n'b'").functions[0].doc, None);
}

/// Returns the line of the first such instruction in the module body.
fn line_of(source: &str, op: Op) -> String {
    let program = program(source);
    let main = &program.functions[0];
    let mut instructions = main.instructions.iter();
    let index = instructions
        .position(|instruction| instruction.op == op)
        .unwrap();
    let mut entries = main.lines.iter().rev();
    let entry = entries
        .find(|entry| usize::try_from(entry.start).unwrap() <= index)
        .unwrap();
    entry.line.to_string()
}

/// A decorator is called in its own line, and not in that of the function.
#[test]
fn a_failing_decorator_has_the_line_of_cpython() {
    let sources = [
        "def d(f): 1()\n\n@d\n\ndef f(): pass",
        "def d(f): 1()\n@(\nd)\n# comment\ndef \\\nf(): pass",
        "def d(f): 1()\n@d\n\nclass f: pass",
    ];
    for (source, expected) in sources.iter().zip(python(FAILING_LINES, &sources)) {
        assert_eq!(line_of(source, Op::Call), expected, "{source}");
    }
}

#[test]
fn syntax_errors_are_the_same_as_in_cpython() {
    let sources = [
        // Order and number of parameters.
        "def f(a, b=1, c): pass",
        "def f(a=1, /, b): pass",
        "def f(a=1,\n b=2,\n c,\n d): pass",
        "def f(*): pass",
        "def f(\n *,\n **k): pass",
        "def f(*, *a): pass",
        "def f(*a,\n *b): pass",
        "def f(*, a, *, b): pass",
        "def f(**k, a): pass",
        "def f(**k,\n *a): pass",
        "def f(**k, **l): pass",
        "def f(**k, /): pass",
        "def f(/, a): pass",
        "def f(a, /, b,\n /): pass",
        "def f(*a, /): pass",
        "def f(a, *, b, /): pass",
        "def f(*a=1): pass",
        "def f(**k\n =1): pass",
        "def f(*a_1é = 1): pass",
        "lambda a, b=1, c: 1",
        "lambda *: 1",
        "lambda *, **k: 1",
        "lambda *a, *b: 1",
        "lambda **k, a: 1",
        "lambda /, a: 1",
        "lambda a, /, b, /: 1",
        "lambda *a, /: 1",
        "lambda *a=1: 1",
        "lambda **k=1: 1",
        // Names of parameters.
        "def f(a, a): pass",
        "def f(a, /,\n *,\n a): pass",
        "def f(a, *a): pass",
        "def f(*a, **a): pass",
        "lambda a, a: 1",
        "class C:\n def f(__a, _C__a): pass",
        "def f(__debug__): pass",
        "def f(a,\n *,\n __debug__): pass",
        "def f(*__debug__): pass",
        "def f(**__debug__): pass",
        "lambda __debug__: 1",
        "(lambda *,\n __debug__=1: 1)",
        // The parameters come before the decorators, and the name after the body.
        "@(lambda __debug__: 1)\ndef f(\n __debug__): pass",
        "@d\n@e\ndef __debug__(): pass",
        "def __debug__():\n return\n break",
        "def f():\n nonlocal x",
        "def f(x):\n def g():\n  global x\n  def h():\n   nonlocal x",
        "while 1:\n def f():\n  break",
        "for_ = 1\nwhile 1:\n lambda: 1\n def f():\n  continue",
    ];
    for (source, expected) in sources.iter().zip(python(ERRORS, &sources)) {
        assert_eq!(describe(&error(source)), expected, "\n{source}");
    }
}

#[test]
fn what_is_missing_is_named() {
    for (source, line, feature) in [
        ("async def f(): pass", 1, "async def"),
        ("@d\nasync def f(): pass", 2, "async def"),
        ("def f[T](): pass", 1, "a type parameter"),
        ("def f():\n def g(): yield", 2, "yield"),
        ("lambda: (yield)", 1, "yield"),
    ] {
        let error = error(source);
        assert_eq!(
            (error.kind, error.line),
            (CompileErrorKind::Unsupported, line),
            "{source}"
        );
        assert_eq!(
            error.message,
            format!("{feature} is not supported yet"),
            "{source}"
        );
    }
}

#[test]
fn functions_can_be_nested_as_deep_as_in_cpython() {
    let mut source = String::new();
    for depth in 0..99 {
        source += &" ".repeat(depth);
        source += "def f(a=lambda b: [b for b in a]):\n";
    }
    source += &" ".repeat(99);
    source += "pass";
    assert_eq!(program(&source).functions.len(), 1 + 2 * 99);
    let lambdas = format!("x = {}1", "lambda a: ".repeat(400));
    assert_eq!(program(&lambdas).functions.len(), 401);
    let defaults = format!("x = {}1{}", "(lambda a=".repeat(190), ": 1)".repeat(190));
    assert_eq!(program(&defaults).functions.len(), 191);
}
