//! Checks the instructions for class statements.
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
use kringel_compiler::CompileErrorKind;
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

/// Compares a class body without the instructions for the cell and `__module__`.
///
/// The first register for temporary values is 1, or 2 if there is a cell.
fn assert_body(source: &str, name: &str, register: u16, expected: &[&str]) {
    let mut start = vec![
        format!("LoadNamespace {register} __name__"),
        format!("JumpIfSet {register} 1"),
        format!("LoadGlobal {register} __name__"),
        format!("StoreNamespace {register} __module__"),
    ];
    if register == 2 {
        start.insert(0, "MakeCell 1 0".to_owned());
    }
    let mut lines: Vec<_> = start.iter().map(String::as_str).collect();
    lines.extend(expected);
    assert_instructions(source, name, &lines);
}

#[test]
fn a_class_gets_its_body_name_and_bases() {
    assert_instructions(
        "class C: pass",
        "<module>",
        &[
            "MakeFunction 0 C",
            "LoadConst 1 \"C\"",
            "BuildTuple 2 2 0",
            "MakeClass 0 0 0",
            "StoreGlobal 0 C",
        ],
    );
    assert_instructions(
        "def f(A, B):\n class C(A, B): pass",
        "f",
        &[
            "MakeFunction 3 C",
            "LoadConst 4 \"C\"",
            "Move 5 0",
            "Move 6 1",
            "BuildTuple 5 5 2",
            "MakeClass 2 3 0",
        ],
    );
}

#[test]
fn bases_with_a_star_go_through_a_list() {
    assert_instructions(
        "class C(A, *B, D, *E): pass",
        "<module>",
        &[
            "MakeFunction 0 C",
            "LoadConst 1 \"C\"",
            "LoadGlobal 2 A",
            "BuildList 2 2 1",
            "LoadGlobal 3 B",
            "ListExtend 2 3",
            "LoadGlobal 3 D",
            "ListAppend 2 3",
            "LoadGlobal 3 E",
            "ListExtend 2 3",
            "ListToTuple 2 2",
            "MakeClass 0 0 0",
            "StoreGlobal 0 C",
        ],
    );
}

#[test]
fn keywords_are_collected_in_a_dictionary() {
    assert_instructions(
        "class C(metaclass=M, x=1): pass",
        "<module>",
        &[
            "MakeFunction 0 C",
            "LoadConst 1 \"C\"",
            "BuildTuple 2 2 0",
            "LoadConst 3 \"metaclass\"",
            "LoadGlobal 4 M",
            "LoadConst 5 \"x\"",
            "LoadInt 6 1",
            "BuildDict 3 3 2",
            "MakeClass 0 0 1",
            "StoreGlobal 0 C",
        ],
    );
    // The bases come first, also if they are written later.
    assert_instructions(
        "class C(x=1, *A, **B, **D, y=2): pass",
        "<module>",
        &[
            "MakeFunction 0 C",
            "LoadConst 1 \"C\"",
            "BuildList 2 2 0",
            "LoadGlobal 3 A",
            "ListExtend 2 3",
            "ListToTuple 2 2",
            "LoadConst 3 \"x\"",
            "LoadInt 4 1",
            "BuildDict 3 3 1",
            "LoadGlobal 4 B",
            "KeywordsUpdate 3 4",
            "LoadGlobal 4 D",
            "KeywordsUpdate 3 4",
            "LoadConst 4 \"y\"",
            "LoadInt 5 2",
            "BuildDict 4 4 1",
            "KeywordsUpdate 3 4",
            "MakeClass 0 0 1",
            "StoreGlobal 0 C",
        ],
    );
    assert_instructions(
        "class C(**A): pass",
        "<module>",
        &[
            "MakeFunction 0 C",
            "LoadConst 1 \"C\"",
            "BuildTuple 2 2 0",
            "BuildDict 3 3 0",
            "LoadGlobal 4 A",
            "KeywordsUpdate 3 4",
            "MakeClass 0 0 1",
            "StoreGlobal 0 C",
        ],
    );
}

#[test]
fn decorators_come_before_the_bases() {
    assert_instructions(
        "@a\n@b\nclass C(A): pass",
        "<module>",
        &[
            "LoadGlobal 0 a",
            "LoadGlobal 1 b",
            "MakeFunction 2 C",
            "LoadConst 3 \"C\"",
            "LoadGlobal 4 A",
            "BuildTuple 4 4 1",
            "MakeClass 2 2 0",
            "Call 1 1 1",
            "Call 0 0 1",
            "StoreGlobal 0 C",
        ],
    );
}

#[test]
fn a_body_sets_its_module_name_and_doc_string() {
    assert_body(
        "class A:\n class B:\n  'doc'\n  x = 1",
        "B",
        1,
        &[
            "LoadConst 1 \"A.B\"",
            "StoreNamespace 1 __qualname__",
            "LoadConst 1 \"doc\"",
            "StoreNamespace 1 __doc__",
            "LoadInt 1 1",
            "StoreNamespace 1 x",
        ],
    );
    for source in ["class C:\n pass\n 'doc'", "class C:\n 'a' + 'b'"] {
        let program = program(source);
        assert!(
            !program.names.iter().any(|name| name == "__doc__"),
            "{source}"
        );
    }
    let program = program("class C: pass");
    let body = function(&program, "C");
    assert_eq!((body.positional, body.positional_only), (1, 1));
    assert_eq!(body.locals, [".namespace"]);
}

#[test]
fn annotations_are_created_before_the_doc_string_is_stored() {
    assert_body(
        "class C:\n 'doc'\n x: 1",
        "C",
        1,
        &[
            "LoadConst 1 \"C\"",
            "StoreNamespace 1 __qualname__",
            "LoadNamespace 1 __annotations__",
            "JumpIfSet 1 2",
            "BuildDict 1 1 0",
            "StoreNamespace 1 __annotations__",
            "LoadConst 1 \"doc\"",
            "StoreNamespace 1 __doc__",
            "LoadInt 1 1",
            "LoadNamespace 2 __annotations__",
            "JumpIfSet 2 1",
            "LoadGlobal 2 __annotations__",
            "LoadConst 3 \"x\"",
            "SetItem 2 3 1",
        ],
    );
}

#[test]
fn a_body_stores_the_cell_for_its_class() {
    assert_body(
        "class C:\n def f(self): return __class__",
        "C",
        2,
        &[
            "LoadConst 2 \"C\"",
            "StoreNamespace 2 __qualname__",
            "MakeFunction 2 f",
            "SetClosure 2 1 1",
            "StoreNamespace 2 f",
            "StoreNamespace 1 __classcell__",
        ],
    );
}

#[test]
fn the_cell_for_the_class_goes_through_several_levels() {
    // Kringel does not have `super` yet, so the program has to set it.
    let source = "\
super = 1
class A:
    class B:
        def f(self):
            def g():
                return [lambda: super for x in y]
            class C:
                def h(self): pass
";
    let program = program(source);
    let stores_cell = |name| {
        let names = &program.names;
        let index = names
            .iter()
            .position(|name| name == "__classcell__")
            .unwrap();
        let body = function(&program, name);
        body.instructions.iter().any(|instruction| {
            instruction.op == kringel_bytecode::Op::StoreNamespace
                && usize::try_from(instruction.value()) == Ok(index)
        })
    };
    // Only the innermost class around the function with `super` gets a cell.
    assert_eq!(["A", "B", "C"].map(stores_cell), [false, true, false]);
    for name in ["f", "g", "<lambda>"] {
        assert_eq!(function(&program, name).free, ["__class__"], "{name}");
    }
}

#[test]
fn the_name_of_a_class_is_not_mangled_but_its_variable_is() {
    assert_body(
        "class A:\n class __B(__D): pass",
        "A",
        1,
        &[
            "LoadConst 1 \"A\"",
            "StoreNamespace 1 __qualname__",
            "MakeFunction 1 __B",
            "LoadConst 2 \"__B\"",
            "LoadNamespace 3 _A__D",
            "JumpIfSet 3 1",
            "LoadGlobal 3 _A__D",
            "BuildTuple 3 3 1",
            "MakeClass 1 1 0",
            "StoreNamespace 1 _A__B",
        ],
    );
}

#[test]
fn a_method_can_use_the_variables_of_a_function_around_the_class() {
    let source = "def f(x):\n class C:\n  y = x\n  def g(self): return x";
    assert_instructions(
        source,
        "f",
        &[
            "MakeCell 0 1",
            "MakeFunction 2 C",
            "SetClosure 2 0 1",
            "LoadConst 3 \"C\"",
            "BuildTuple 4 4 0",
            "MakeClass 1 2 0",
        ],
    );
    assert_eq!(function(&program(source), "C").free, ["x"]);
}

#[test]
fn syntax_errors_are_the_same_as_in_cpython() {
    let sources = [
        "class C:\n return",
        "def f():\n class C:\n  return 1",
        "class C:\n def f(self): pass\n return",
        "class C:\n while 1:\n  return",
        "while 1:\n class C:\n  break",
        "while 1:\n class C:\n  continue",
        "@d\nclass __debug__: pass",
        "class C(__debug__=1): pass",
        "class C(a=1,\n a=2): pass",
        "class C(a=1, b=2,\n b=2,\n a=3): pass",
        "class C(a=1, **k, a=2): pass",
        // The body comes before the bases.
        "class C(__debug__=1):\n return",
        "class C:\n __debug__ = 1",
        "class C:\n [x := 1 for y in z]",
        "class C:\n nonlocal x",
        "class C:\n def f(self):\n  nonlocal x",
        "class C:\n x = 1\n def f(self):\n  nonlocal x",
    ];
    for (source, expected) in sources.iter().zip(python(ERRORS, &sources)) {
        assert_eq!(describe(&error(source)), expected, "\n{source}");
    }
}

#[test]
fn a_type_parameter_is_not_supported_yet() {
    let error = error("@d\nclass C[T]: pass");
    assert_eq!((error.kind, error.line), (CompileErrorKind::Unsupported, 2));
    assert_eq!(error.message, "a type parameter is not supported yet");
}

#[test]
fn classes_can_be_nested_as_deep_as_in_cpython() {
    let mut source = String::new();
    for depth in 0..99 {
        source += &" ".repeat(depth);
        source += "class C(lambda: 1):\n";
    }
    source += &" ".repeat(99);
    source += "pass";
    assert_eq!(program(&source).functions.len(), 1 + 2 * 99);
}
