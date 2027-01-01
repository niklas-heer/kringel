//! Checks the instructions for list, set and dictionary comprehensions.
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

use common::{ERRORS, FAILING_LINES, describe, error, python};
use kringel_bytecode::Op;
use kringel_compiler::CompileErrorKind;
use listing::{assert_instructions, function, line_of, program};

#[test]
fn each_kind_adds_its_items_to_a_new_collection() {
    assert_instructions(
        "def f(a):\n return [x for x in a]",
        "f",
        &[
            "GetIter 3 0",
            "BuildList 2 2 0",
            "ForIter 1 3",
            "Jump 2",
            "ListAppend 2 1",
            "Jump -4",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a):\n return {x + 1 for x in a}",
        "f",
        &[
            "GetIter 3 0",
            "BuildSet 2 2 0",
            "ForIter 1 3",
            "Jump 4",
            "LoadInt 4 1",
            "Add 4 1 4",
            "SetAdd 2 4",
            "Jump -6",
            "Return 2",
        ],
    );
    // The key comes before the value.
    assert_instructions(
        "def f(a):\n return {b(x): c(x) for x in a}",
        "f",
        &[
            "GetIter 3 0",
            "BuildDict 2 2 0",
            "ForIter 1 3",
            "Jump 8",
            "LoadGlobal 4 b",
            "Move 5 1",
            "Call 4 4 1",
            "LoadGlobal 5 c",
            "Move 6 1",
            "Call 5 5 1",
            "DictSet 2 4 5",
            "Jump -10",
            "Return 2",
        ],
    );
}

#[test]
fn conditions_and_inner_loops_go_back_to_the_right_place() {
    assert_instructions(
        "def f(a):\n return [y for x in a if x if not a for y in x if y]",
        "f",
        &[
            "GetIter 4 0",
            "BuildList 3 3 0",
            "ForIter 1 4",
            "Jump 9",
            "JumpIfFalse 1 -3",
            "JumpIfTrue 0 -4",
            "GetIter 5 1",
            "ForIter 2 5",
            "Jump 3",
            "JumpIfFalse 2 -3",
            "ListAppend 3 2",
            "Jump -5",
            "Jump -11",
            "Return 3",
        ],
    );
}

/// Only the first iterable belongs to the scope outside.
#[test]
fn the_first_iterable_is_evaluated_outside() {
    assert_instructions(
        "def f(x):\n return [x for x in x]",
        "f",
        &[
            "GetIter 3 0",
            "BuildList 2 2 0",
            "ForIter 1 3",
            "Jump 2",
            "ListAppend 2 1",
            "Jump -4",
            "Return 2",
        ],
    );
}

#[test]
fn the_arguments_before_it_stay_as_they_are() {
    assert_instructions(
        "def f(a):\n f(1, [x for x in a], 2)",
        "f",
        &[
            "LoadGlobal 2 f",
            "LoadInt 3 1",
            "GetIter 5 0",
            "BuildList 4 4 0",
            "ForIter 1 5",
            "Jump 2",
            "ListAppend 4 1",
            "Jump -4",
            "LoadInt 5 2",
            "Call 2 2 3",
        ],
    );
}

/// The comprehension can still read the old value, and it can fail.
#[test]
fn the_target_changes_at_the_end() {
    assert_instructions(
        "def f(a):\n a = [a for x in a]",
        "f",
        &[
            "GetIter 3 0",
            "BuildList 2 2 0",
            "ForIter 1 3",
            "Jump 2",
            "ListAppend 2 0",
            "Jump -4",
            "Move 0 2",
        ],
    );
}

#[test]
fn a_captured_variable_gets_one_cell_for_each_run() {
    assert_instructions(
        "def f(a):\n while a:\n  [lambda: x for x in a]",
        "f",
        &[
            "JumpIfFalse 0 11",
            "GetIter 3 0",
            "MakeCell 1 0",
            "BuildList 2 2 0",
            "ForIter 4 3",
            "Jump 5",
            "StoreCell 1 4",
            "MakeFunction 4 <lambda>",
            "SetClosure 4 1 1",
            "ListAppend 2 4",
            "Jump -7",
            "JumpIfTrue 0 -11",
        ],
    );
}

#[test]
fn comprehensions_can_contain_each_other() {
    // In the element.
    assert_instructions(
        "def f(a):\n return [[x for y in x] for x in a]",
        "f",
        &[
            "GetIter 4 0",
            "BuildList 3 3 0",
            "ForIter 1 4",
            "Jump 8",
            "GetIter 6 1",
            "BuildList 5 5 0",
            "ForIter 2 6",
            "Jump 2",
            "ListAppend 5 1",
            "Jump -4",
            "ListAppend 3 5",
            "Jump -10",
            "Return 3",
        ],
    );
    // In the iterable. The result is only written after its last use.
    assert_instructions(
        "def f(a):\n return [x for x in [y for y in a]]",
        "f",
        &[
            "GetIter 5 0",
            "BuildList 4 4 0",
            "ForIter 1 5",
            "Jump 2",
            "ListAppend 4 1",
            "Jump -4",
            "GetIter 4 4",
            "BuildList 3 3 0",
            "ForIter 2 4",
            "Jump 2",
            "ListAppend 3 2",
            "Jump -4",
            "Return 3",
        ],
    );
}

#[test]
fn every_kind_of_target_works() {
    assert_instructions(
        "def f(a, i):\n return [b for a[i], (b, *c) in a]",
        "f",
        &[
            "GetIter 5 0",
            "BuildList 4 4 0",
            "ForIter 6 5",
            "Jump 7",
            "Unpack 7 6 2",
            "SetItem 0 1 7",
            "UnpackRest 9 8 256",
            "Move 2 9",
            "Move 3 10",
            "ListAppend 4 2",
            "Jump -9",
            "Return 4",
        ],
    );
}

#[test]
fn a_key_keeps_its_value_if_the_value_of_the_entry_changes_the_variable() {
    assert_instructions(
        "def f(a, y):\n return {y: (y := x) for x in a}",
        "f",
        &[
            "GetIter 4 0",
            "BuildDict 3 3 0",
            "ForIter 2 4",
            "Jump 4",
            "Move 5 1",
            "Move 1 2",
            "DictSet 3 5 1",
            "Jump -6",
            "Return 3",
        ],
    );
}

#[test]
fn it_works_in_a_module_and_in_a_class_body() {
    assert_instructions(
        "x = [y for y in z]",
        "<module>",
        &[
            "LoadGlobal 2 z",
            "GetIter 2 2",
            "BuildList 1 1 0",
            "ForIter 0 2",
            "Jump 2",
            "ListAppend 1 0",
            "Jump -4",
            "StoreGlobal 1 x",
        ],
    );
    // Only the first iterable sees the names of the class.
    assert_instructions(
        "class C:\n x = [y(z) for y in z]",
        "C",
        &[
            "LoadNamespace 3 __name__",
            "JumpIfSet 3 1",
            "LoadGlobal 3 __name__",
            "StoreNamespace 3 __module__",
            "LoadConst 3 \"C\"",
            "StoreNamespace 3 __qualname__",
            "LoadNamespace 4 z",
            "JumpIfSet 4 1",
            "LoadGlobal 4 z",
            "GetIter 4 4",
            // `vars()` and `dir()` see from this register that a comprehension runs.
            "LoadSpecial 2 2",
            "BuildList 3 3 0",
            "ForIter 1 4",
            "Jump 5",
            "Move 5 1",
            "LoadGlobal 6 z",
            "Call 5 5 1",
            "ListAppend 3 5",
            "Jump -7",
            "LoadSpecial 2 0",
            "Jump 2",
            // Reset the marker on an exceptional exit too.
            "LoadSpecial 2 0",
            "Reraise",
            "StoreNamespace 3 x",
        ],
    );
}

#[test]
fn a_variable_that_is_read_too_early_is_unset() {
    for comprehension in ["[z for x in a if z for z in a]", "[z for a[z], z in a]"] {
        let program = program(&format!("def f(a):\n while a:\n  {comprehension}"));
        let f = function(&program, "f");
        let count = |op| f.instructions.iter().filter(|other| other.op == op).count();
        let counts = (count(Op::DeleteLocal), count(Op::CheckLocal));
        assert_eq!(counts, (1, 1), "{comprehension}");
    }
}

#[test]
fn many_loops_need_no_recursion() {
    let source = format!("def f(a):\n [1{}]", " for x in a".repeat(490));
    let program = program(&source);
    let instructions = &function(&program, "f").instructions;
    let loops = instructions.iter().filter(|other| other.op == Op::ForIter);
    assert_eq!(loops.count(), 490);
}

#[test]
fn it_can_be_nested_as_deep_as_the_parser_allows() {
    let source = format!("{}1{}", "[".repeat(190), " for x in a]".repeat(190));
    assert_eq!(program(&source).functions[0].locals.len(), 190);
    let source = format!("{}a{}", "[x for x in ".repeat(190), "]".repeat(190));
    assert_eq!(program(&source).functions[0].locals.len(), 190);
}

/// Each step has its own line, and not that of the whole comprehension.
#[test]
fn a_failing_step_has_the_line_of_cpython() {
    const ITERATOR: &str = "class I:\n def __iter__(self): return self\n def __next__(self): 1()\n";
    let next = format!("{ITERATOR}[\n0\nfor x in\nI()]");
    let cases = [
        ("[\n0\nfor x in\n1]", Op::GetIter),
        (&next, Op::ForIter),
        ("{\n[]\nfor x in\n'a'}", Op::SetAdd),
        ("{\n[]:\n0\nfor x in\n'a'}", Op::DictSet),
    ];
    let sources = cases.map(|(source, _)| source);
    for ((source, op), expected) in cases.iter().zip(python(FAILING_LINES, &sources)) {
        assert_eq!(line_of(source, *op), expected, "{source}");
    }
}

#[test]
fn syntax_errors_are_the_same_as_in_cpython() {
    let sources = [
        "[x async for x in y]",
        "def f():\n return {x for y in z\n async for x in y}",
        "[x\n for __debug__ in y]",
        "[(x := 1) for x in y]",
        "[1 for x in (y := z)]",
        "[1 for x in y for z in [w for w in (v := y)]]",
        "class C:\n x = {1: (z := 2) for y in x}",
    ];
    for (source, expected) in sources.iter().zip(python(ERRORS, &sources)) {
        assert_eq!(describe(&error(source)), expected, "\n{source}");
    }
}

#[test]
fn a_generator_expression_is_not_supported_yet() {
    for (source, line) in [
        ("(x for x in y)", 1),
        ("print(\nx for x in y)", 2),
        ("def f():\n return [\n (x for x in y) for y in z]", 3),
        ("class C:\n x = (\n  y async for y in z)", 2),
        ("[x for x in (y for y in z)]", 1),
    ] {
        let error = error(source);
        assert_eq!(
            (error.kind, error.line),
            (CompileErrorKind::Unsupported, line),
            "{source}"
        );
        assert_eq!(error.message, "a generator expression is not supported yet");
    }
}
