//! Checks the instructions for expressions.
//!
//! `compile` also runs the verifier on every program here.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

mod listing;

use std::fmt::Write;

use kringel_bytecode::{Constant, Op};
use listing::{assert_instructions, function, program};

#[test]
fn a_later_operand_can_change_a_local_that_was_read_before() {
    assert_instructions(
        "def f(a):\n return a + (a := 1)",
        "f",
        &["Move 1 0", "LoadInt 0 1", "Add 1 1 0", "Return 1"],
    );
    // Nothing changes `a` here, so it needs no copy.
    assert_instructions(
        "def f(a, b):\n return a + (b := 1)",
        "f",
        &["LoadInt 1 1", "Add 2 0 1", "Return 2"],
    );
    assert_instructions(
        "def f(a, b):\n return a + b[(a := 1)]",
        "f",
        &[
            "Move 2 0",
            "LoadInt 0 1",
            "GetItem 3 1 0",
            "Add 2 2 3",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a, b):\n return a < b((a := 1))",
        "f",
        &[
            "Move 2 0",
            "Move 3 1",
            "LoadInt 4 1",
            "Move 0 4",
            "Call 3 3 1",
            "Lt 2 2 3",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a):\n return a[(a := 1)]",
        "f",
        &["Move 1 0", "LoadInt 0 1", "GetItem 1 1 0", "Return 1"],
    );
    assert_instructions(
        "def f(a):\n return f'{a}{(a := 1)}'",
        "f",
        &[
            "FormatValue 1 0 0",
            "LoadInt 0 1",
            "FormatValue 2 0 0",
            "BuildString 1 1 2",
            "Return 1",
        ],
    );
    assert_instructions(
        "def f(a):\n return a < 1 < (a := 2)",
        "f",
        &[
            "LoadInt 2 1",
            "Lt 1 0 2",
            "JumpIfFalse 1 2",
            "LoadInt 0 2",
            "Lt 1 2 0",
            "Return 1",
        ],
    );
    assert_instructions(
        "def f(a):\n return a < (a := 1) < 2",
        "f",
        &[
            "Move 2 0",
            "LoadInt 0 1",
            "Lt 1 2 0",
            "JumpIfFalse 1 2",
            "LoadInt 3 2",
            "Lt 1 0 3",
            "Return 1",
        ],
    );
    // A comprehension can contain the assignment.
    assert_instructions(
        "def f(a, b):\n return a + [(a := c) for c in b]",
        "f",
        &[
            "Move 3 0",
            "GetIter 5 1",
            "BuildList 4 4 0",
            "ForIter 2 5",
            "Jump 3",
            "Move 0 2",
            "ListAppend 4 0",
            "Jump -5",
            "Add 3 3 4",
            "Return 3",
        ],
    );
}

/// `__a` and `_C__a` are the same variable in the class `C`.
#[test]
fn a_later_operand_can_use_another_spelling_of_a_private_name() {
    for (left, right) in [("__a", "_C__a"), ("_C__a", "__a")] {
        assert_instructions(
            &format!("class C:\n def f(__a): return {left} + ({right} := 1)"),
            "f",
            &["Move 1 0", "LoadInt 0 1", "Add 1 1 0", "Return 1"],
        );
    }
    // These are two variables outside of a class.
    assert_instructions(
        "def f(__a, _C__a): return __a + (_C__a := 1)",
        "f",
        &["LoadInt 1 1", "Add 2 0 1", "Return 2"],
    );
}

#[test]
fn an_assignment_in_an_expression_gives_the_local_itself() {
    assert_instructions(
        "def f(a):\n return (b := a) + b",
        "f",
        &["Move 1 0", "Add 2 1 1", "Return 2"],
    );
    assert_instructions(
        "(x := 1).y",
        "<module>",
        &["LoadInt 0 1", "StoreGlobal 0 x", "GetAttr 0 0 y"],
    );
}

#[test]
fn a_chain_of_comparisons_evaluates_each_operand_once() {
    // The first comparison that is false gives the value.
    assert_instructions(
        "def f(a, b, c):\n return a < b < c",
        "f",
        &["Lt 3 0 1", "JumpIfFalse 3 1", "Lt 3 1 2", "Return 3"],
    );
    assert_instructions(
        "def f(a):\n return a() == a(1) is not None in a",
        "f",
        &[
            "Move 2 0",
            "Call 2 2 0",
            "Move 3 0",
            "LoadInt 4 1",
            "Call 3 3 1",
            "Eq 1 2 3",
            "JumpIfFalse 1 4",
            "LoadSpecial 4 0",
            "IsNot 1 3 4",
            "JumpIfFalse 1 1",
            "In 1 4 0",
            "Return 1",
        ],
    );
    // As a condition, it needs no value.
    assert_instructions(
        "def f(a, b, c):\n if a < b < c: a()",
        "f",
        &[
            "Lt 3 0 1",
            "JumpIfFalse 3 4",
            "Lt 3 1 2",
            "JumpIfFalse 3 2",
            "Move 3 0",
            "Call 3 3 0",
        ],
    );
    assert_instructions(
        "def f(a, b, c):\n while not a < b < c: a()",
        "f",
        &[
            "Lt 3 0 1",
            "JumpIfFalse 3 2",
            "Lt 3 1 2",
            "JumpIfTrue 3 6",
            "Move 3 0",
            "Call 3 3 0",
            "Lt 3 0 1",
            "JumpIfFalse 3 -4",
            "Lt 3 1 2",
            "JumpIfFalse 3 -6",
        ],
    );
}

#[test]
fn short_displays_evaluate_all_items_first() {
    assert_instructions(
        "def f(a, b):\n return [a, b, 1]",
        "f",
        &[
            "Move 2 0",
            "Move 3 1",
            "LoadInt 4 1",
            "BuildList 2 2 3",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a, b):\n return a, b",
        "f",
        &["Move 2 0", "Move 3 1", "BuildTuple 2 2 2", "Return 2"],
    );
    assert_instructions(
        "def f(a, b):\n return {a, b}",
        "f",
        &["Move 2 0", "Move 3 1", "BuildSet 2 2 2", "Return 2"],
    );
    assert_instructions(
        "def f(a, b):\n return {a: 1, b: a}",
        "f",
        &[
            "Move 2 0",
            "LoadInt 3 1",
            "Move 4 1",
            "Move 5 0",
            "BuildDict 2 2 2",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f():\n return [], {}, ()",
        "f",
        &[
            "BuildList 0 0 0",
            "BuildDict 1 1 0",
            "LoadConst 2 ()",
            "BuildTuple 0 0 3",
            "Return 0",
        ],
    );
}

#[test]
fn items_after_a_star_are_added_one_by_one() {
    assert_instructions(
        "def f(a, b):\n return [a, *b, 1]",
        "f",
        &[
            "Move 2 0",
            "BuildList 2 2 1",
            "ListExtend 2 1",
            "LoadInt 3 1",
            "ListAppend 2 3",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a, b):\n return *a, b",
        "f",
        &[
            "BuildList 2 2 0",
            "ListExtend 2 0",
            "ListAppend 2 1",
            "ListToTuple 2 2",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a, b):\n return {*a, b}",
        "f",
        &["BuildSet 2 2 0", "SetUpdate 2 0", "SetAdd 2 1", "Return 2"],
    );
    assert_instructions(
        "def f(a, b):\n return {a: 1, **b, b: 2}",
        "f",
        &[
            "Move 2 0",
            "LoadInt 3 1",
            "BuildDict 2 2 1",
            "DictUpdate 2 1",
            "Move 3 1",
            "LoadInt 4 2",
            "BuildDict 3 3 1",
            "DictUpdate 2 3",
            "Return 2",
        ],
    );
}

#[test]
fn an_index_can_be_a_slice_or_a_tuple() {
    assert_instructions(
        "def f(a, b):\n return a[b]",
        "f",
        &["GetItem 2 0 1", "Return 2"],
    );
    assert_instructions(
        "def f(a, b):\n return a[b:]",
        "f",
        &[
            "Move 2 1",
            "LoadSpecial 3 0",
            "LoadSpecial 4 0",
            "BuildSlice 2 2 0",
            "GetItem 2 0 2",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a, b):\n return a[:b:1]",
        "f",
        &[
            "LoadSpecial 2 0",
            "Move 3 1",
            "LoadInt 4 1",
            "BuildSlice 2 2 0",
            "GetItem 2 0 2",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a, b):\n return a[b, ::]",
        "f",
        &[
            "Move 2 1",
            "LoadSpecial 3 0",
            "LoadSpecial 4 0",
            "LoadSpecial 5 0",
            "BuildSlice 3 3 0",
            "BuildTuple 2 2 2",
            "GetItem 2 0 2",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a, b):\n return a[*b, 1]",
        "f",
        &[
            "BuildList 2 2 0",
            "ListExtend 2 1",
            "LoadInt 3 1",
            "ListAppend 2 3",
            "ListToTuple 2 2",
            "GetItem 2 0 2",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a, b):\n a[:] = b",
        "f",
        &[
            "LoadSpecial 2 0",
            "LoadSpecial 3 0",
            "LoadSpecial 4 0",
            "BuildSlice 2 2 0",
            "SetItem 0 2 1",
        ],
    );
    assert_instructions(
        "def f(a, b):\n del a[1:b]",
        "f",
        &[
            "LoadInt 2 1",
            "Move 3 1",
            "LoadSpecial 4 0",
            "BuildSlice 2 2 0",
            "DeleteItem 0 2 0",
        ],
    );
}

#[test]
fn a_method_call_creates_no_bound_method() {
    assert_instructions(
        "def f(a, b):\n return a.x(b, 1)",
        "f",
        &[
            "LoadMethod 2 0 x",
            "Move 4 1",
            "LoadInt 5 1",
            "CallMethod 2 2 2",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a):\n a.x.y()",
        "f",
        &["GetAttr 1 0 x", "LoadMethod 1 1 y", "CallMethod 1 1 0"],
    );
    // Keywords and stars need the method as a value.
    assert_instructions(
        "def f(a, b):\n return a.x(y=b)",
        "f",
        &[
            "GetAttr 2 0 x",
            "Move 3 1",
            "CallKeywords 2 2 1",
            "KeywordNames (\"y\")",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a, b):\n return a.x(*b)",
        "f",
        &["GetAttr 2 0 x", "Move 3 1", "CallSpread 2 2 0", "Return 2"],
    );
}

#[test]
fn calls_with_keywords_store_their_names_once() {
    assert_instructions(
        "def f(a, b):\n return a(b, x=1, y=b)",
        "f",
        &[
            "Move 2 0",
            "Move 3 1",
            "LoadInt 4 1",
            "Move 5 1",
            "CallKeywords 2 2 3",
            "KeywordNames (\"x\", \"y\")",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a):\n a(x=1)\n a(x=2)",
        "f",
        &[
            "Move 1 0",
            "LoadInt 2 1",
            "CallKeywords 1 1 1",
            "KeywordNames (\"x\")",
            "Move 1 0",
            "LoadInt 2 2",
            "CallKeywords 1 1 1",
            "KeywordNames (\"x\")",
        ],
    );
}

#[test]
fn a_call_with_stars_collects_its_arguments() {
    // The call itself turns the only value with a star into a tuple.
    assert_instructions(
        "def f(a, b):\n return a(*b)",
        "f",
        &["Move 2 0", "Move 3 1", "CallSpread 2 2 0", "Return 2"],
    );
    assert_instructions(
        "def f(a, b):\n return a(1, *b, a)",
        "f",
        &[
            "Move 2 0",
            "LoadInt 3 1",
            "BuildList 3 3 1",
            "ListExtend 3 1",
            "ListAppend 3 0",
            "ListToTuple 3 3",
            "CallSpread 2 2 0",
            "Return 2",
        ],
    );
    assert_instructions(
        "def f(a, b):\n return a(*b, x=1)",
        "f",
        &[
            "Move 2 0",
            "Move 3 1",
            "LoadConst 4 \"x\"",
            "LoadInt 5 1",
            "BuildDict 4 4 1",
            "CallSpread 2 2 1",
            "Return 2",
        ],
    );
    // A single `**mapping` goes straight to `CallSpread` without an intermediate dictionary.
    assert_instructions(
        "def f(a, b):\n return a(**b)",
        "f",
        &[
            "Move 2 0",
            "LoadConst 3 ()",
            "Move 4 1",
            "CallSpread 2 2 1",
            "Return 2",
        ],
    );
    // Two `**mapping` groups still merge into an intermediate dictionary.
    assert_instructions(
        "def f(a, b, c):\n return a(**b, **c)",
        "f",
        &[
            "Move 3 0",
            "LoadConst 4 ()",
            "BuildDict 5 5 0",
            "KeywordsUpdate 5 1",
            "KeywordsUpdate 5 2",
            "CallSpread 3 3 1",
            "Return 3",
        ],
    );
    // Each group of keywords is checked before the next value is evaluated.
    assert_instructions(
        "def f(a, b):\n return a(1, x=2, **b, y=3)",
        "f",
        &[
            "Move 2 0",
            "LoadInt 3 1",
            "BuildTuple 3 3 1",
            "LoadConst 4 \"x\"",
            "LoadInt 5 2",
            "BuildDict 4 4 1",
            "KeywordsUpdate 4 1",
            "LoadConst 5 \"y\"",
            "LoadInt 6 3",
            "BuildDict 5 5 1",
            "KeywordsUpdate 4 5",
            "CallSpread 2 2 1",
            "Return 2",
        ],
    );
}

#[test]
fn an_f_string_converts_only_what_it_needs_to() {
    assert_instructions(
        "def f(a):\n return f'{a}'",
        "f",
        &["FormatValue 1 0 0", "Return 1"],
    );
    assert_instructions(
        "def f(a):\n return f'{a!r}b{{{a!s:>5}{a!a}'",
        "f",
        &[
            "FormatValue 1 0 2",
            "LoadConst 2 \"b{\"",
            "Move 3 0",
            "LoadConst 4 \">5\"",
            "FormatValue 3 3 5",
            "FormatValue 4 0 3",
            "BuildString 1 1 4",
            "Return 1",
        ],
    );
    // Text next to each other is one part.
    assert_instructions(
        "def f(a):\n return 'b' f'c{a}' 'd' f'e'",
        "f",
        &[
            "LoadConst 1 \"bc\"",
            "FormatValue 2 0 0",
            "LoadConst 3 \"de\"",
            "BuildString 1 1 3",
            "Return 1",
        ],
    );
    assert_instructions(
        "def f(a):\n return f'{a:{a}x{a!r}}'",
        "f",
        &[
            "Move 1 0",
            "FormatValue 2 0 0",
            "LoadConst 3 \"x\"",
            "FormatValue 4 0 2",
            "BuildString 2 2 3",
            "FormatValue 1 1 4",
            "Return 1",
        ],
    );
    // With `=`, the value has the conversion `!r`, but not with a format specification.
    assert_instructions(
        "def f(a):\n return f'{a = }{a=:x}{a=!s}'",
        "f",
        &[
            "LoadConst 1 \"a = \"",
            "FormatValue 2 0 2",
            "LoadConst 3 \"a=\"",
            "Move 4 0",
            "LoadConst 5 \"x\"",
            "FormatValue 4 4 4",
            "LoadConst 5 \"a=\"",
            "FormatValue 6 0 1",
            "BuildString 1 1 6",
            "Return 1",
        ],
    );
    assert_instructions(
        "def f():\n return f'', f'a{{'",
        "f",
        &[
            "LoadConst 0 \"\"",
            "LoadConst 1 \"a{\"",
            "BuildTuple 0 0 2",
            "Return 0",
        ],
    );
}

#[test]
fn negative_numbers_and_tuples_are_constants() {
    assert_instructions(
        "def f():\n return -1, -5000000000, -0.0, (1.5, None, ('a', b'b')), ...",
        "f",
        &[
            "LoadConst 0 (Int(\"-1\"), Int(\"-12a05f200\"), -0.0, (1.5, None, (\"a\", Bytes([98]))), Ellipsis)",
            "Return 0",
        ],
    );
    // Nothing else is computed before the program runs.
    assert_instructions(
        "def f():\n return 1 + 2",
        "f",
        &["LoadInt 0 1", "LoadInt 1 2", "Add 0 0 1", "Return 0"],
    );
    assert_instructions(
        "def f():\n return -True",
        "f",
        &["LoadSpecial 0 2", "Neg 0 0 0", "Return 0"],
    );
    assert_instructions(
        "def f():\n return - -1",
        "f",
        &["LoadInt 0 -1", "Neg 0 0 0", "Return 0"],
    );
    assert_instructions(
        "def f():\n return +1, ~1",
        "f",
        &[
            "LoadInt 0 1",
            "Pos 0 0 0",
            "LoadInt 1 1",
            "Invert 1 1 0",
            "BuildTuple 0 0 2",
            "Return 0",
        ],
    );
}

#[test]
fn a_choice_can_be_a_condition() {
    // Each part is tested on its own line, like in `CPython`.
    assert_instructions(
        "def f(a, b, c):\n if a if b else c: a()",
        "f",
        &[
            "JumpIfFalse 1 2",
            "JumpIfFalse 0 4",
            "Jump 1",
            "JumpIfFalse 2 2",
            "Move 3 0",
            "Call 3 3 0",
        ],
    );
    assert_instructions(
        "def f(a, b, c):\n return (a if b else c) + 1",
        "f",
        &[
            "JumpIfFalse 1 2",
            "Move 3 0",
            "Jump 1",
            "Move 3 2",
            "LoadInt 4 1",
            "Add 3 3 4",
            "Return 3",
        ],
    );
}

#[test]
fn each_operator_has_its_instruction() {
    for (operator, op) in [
        ("+", Op::Add),
        ("-", Op::Sub),
        ("*", Op::Mul),
        ("/", Op::TrueDiv),
        ("//", Op::FloorDiv),
        ("%", Op::Mod),
        ("@", Op::MatMul),
        ("**", Op::Pow),
        ("<<", Op::LShift),
        (">>", Op::RShift),
        ("&", Op::And),
        ("|", Op::Or),
        ("^", Op::Xor),
        ("<", Op::Lt),
        ("<=", Op::Le),
        (">", Op::Gt),
        (">=", Op::Ge),
        ("==", Op::Eq),
        ("!=", Op::Ne),
        ("is", Op::Is),
        ("is not", Op::IsNot),
        ("in", Op::In),
        ("not in", Op::NotIn),
        ("+=", Op::InPlaceAdd),
        ("-=", Op::InPlaceSub),
        ("*=", Op::InPlaceMul),
        ("/=", Op::InPlaceTrueDiv),
        ("//=", Op::InPlaceFloorDiv),
        ("%=", Op::InPlaceMod),
        ("@=", Op::InPlaceMatMul),
        ("**=", Op::InPlacePow),
        ("<<=", Op::InPlaceLShift),
        (">>=", Op::InPlaceRShift),
        ("&=", Op::InPlaceAnd),
        ("|=", Op::InPlaceOr),
        ("^=", Op::InPlaceXor),
    ] {
        let program = program(&format!("def f(a, b):\n a {operator} b"));
        let first = function(&program, "f").instructions[0];
        assert_eq!((first.op, first.b, first.c), (op, 0, 1), "{operator}");
    }
    for (operator, op) in [
        ("-", Op::Neg),
        ("+", Op::Pos),
        ("~", Op::Invert),
        ("not ", Op::Not),
    ] {
        let program = program(&format!("def f(a):\n return {operator}a"));
        let first = function(&program, "f").instructions[0];
        assert_eq!((first.op, first.b), (op, 0), "{operator}");
    }
}

#[test]
fn constants_are_shared_only_if_type_and_bits_are_equal() {
    let float = |value: f64| Constant::Float(value.to_bits());
    let constants = |source: &str| program(source).constants;
    assert_eq!(
        constants("f(0.0, -0.0, 1.0, 0.0, -0.0, 1e0, 1e999, -1e999, 1e999)"),
        [
            float(0.0),
            float(-0.0),
            float(1.0),
            float(f64::INFINITY),
            float(f64::NEG_INFINITY)
        ]
    );
    assert_eq!(
        constants("f((1,), (True,), (1.0,), (1,), (True,), (1.0,))"),
        [
            Constant::Int("1".into()),
            Constant::Tuple(vec![0]),
            Constant::True,
            Constant::Tuple(vec![2]),
            float(1.0),
            Constant::Tuple(vec![4]),
        ]
    );
    assert_eq!(
        constants("f((0.0,), (-0.0,), ((0.0,),), ((0.0,),))"),
        [
            float(0.0),
            Constant::Tuple(vec![0]),
            float(-0.0),
            Constant::Tuple(vec![2]),
            Constant::Tuple(vec![1]),
        ]
    );
    assert_eq!(
        constants("f('a', b'a', 'a', b'a')"),
        [Constant::Str("a".into()), Constant::Bytes(b"a".to_vec())]
    );
}

#[test]
fn long_displays_need_few_registers() {
    let registers = |source: &str| program(source).functions[0].registers;
    let list = |item: &str| item.repeat(5000);
    for source in [
        format!("[{}]", list("a,")),
        format!("({})", list("a,")),
        format!("{{{}}}", list("a,")),
        format!("{{{}}}", list("a: b,")),
        format!("[*a, {}]", list("a,")),
        format!("{{**a, {}}}", list("a: b,")),
        format!("a(*a, {})", list("a,")),
        format!("a(**a, {})", keywords(5000)),
        format!("[{}]", list("[a, b],")),
        format!("f'{}'", "{a}".repeat(900)),
    ] {
        let needed = registers(&source);
        assert!(needed < 50, "{needed} registers: {source:.20}");
    }
}

/// A program can notice this: it decides when the hashes of the keys are calculated.
#[test]
fn long_displays_are_built_in_the_steps_of_cpython() {
    let count = |source: &str, op: Op| {
        let program = program(source);
        let instructions = &program.functions[0].instructions;
        instructions.iter().filter(|next| next.op == op).count()
    };
    for (pairs, added, updates) in [
        (15, 0, 0),
        (16, 16, 0),
        (17, 17, 0),
        (18, 17, 1),
        (35, 34, 2),
    ] {
        let source = format!("{{{}}}", "a: b,".repeat(pairs));
        assert_eq!(count(&source, Op::DictSet), added, "{pairs}");
        assert_eq!(count(&source, Op::DictUpdate), updates, "{pairs}");
    }
    for (items, added) in [(30, 0), (31, 31)] {
        let source = format!("[{}]", "a,".repeat(items));
        assert_eq!(count(&source, Op::ListAppend), added, "{items}");
    }
}

fn keywords(count: usize) -> String {
    let mut text = String::new();
    for index in 0..count {
        write!(text, "k{index}=a,").unwrap();
    }
    text
}

/// One byte is not enough for these numbers.
#[test]
fn more_than_255_operands_are_possible() {
    let last = |source: &str, op: Op| {
        let program = program(source);
        let instructions = &program.functions[0].instructions;
        let found = instructions.iter().rfind(|next| next.op == op);
        found.map(|instruction| instruction.c)
    };
    let many = "a,".repeat(300);
    assert_eq!(last(&format!("a({many})"), Op::Call), Some(300));
    assert_eq!(last(&format!("a.b({many})"), Op::CallMethod), Some(300));
    let call = format!("a({many}{})", keywords(300));
    assert_eq!(last(&call, Op::CallKeywords), Some(600));
    assert_eq!(last(&format!("{many} = a"), Op::Unpack), Some(300));
    let starred = |before, after| format!("{}*a,{} = a", "a,".repeat(before), "a,".repeat(after));
    assert_eq!(last(&starred(255, 255), Op::UnpackRest), Some(u16::MAX));
}

/// These come close to the limits of the nesting check. The compiler has its own stack.
#[test]
fn deeply_nested_expressions_and_targets_fit_into_the_stack() {
    let mut blocks = String::new();
    for indent in 0..99 {
        let part = if indent < 20 { "for a in a:" } else { "if a:" };
        writeln!(blocks, "{:indent$}{part}", "").unwrap();
    }
    let nested = |start: &str, end: &str, depth| {
        let (start, end) = (str::repeat(start, depth), str::repeat(end, depth));
        format!("{start}a{end}")
    };
    for expression in [
        nested("a[", "]", 199),
        nested("a[a:", "]", 199),
        nested("[", "]", 199),
        nested("[a, *", "]", 190).replace("*a]", "*[a]]"),
        nested("(a, ", ")", 199),
        nested("{a: ", "}", 199),
        nested("{**", "}", 199),
        nested("a(", ")", 199),
        nested("a(*", ")", 199),
        nested("a(b=", ")", 199),
        nested("a.b(**", ")", 199),
        nested("a < 1 < (", ")", 199),
        nested("(a := ", ")", 199),
        nested("a and (a or ", ")", 199),
        nested("(a if a else ", ")", 199),
        nested("f'{", "}'", 140),
        nested("-a[a + ", "]", 199),
        nested("", ".a", 490),
        nested("", ".a()", 240),
        nested("", "[a]", 490),
        nested("(", ", a)", 199) + " = a",
        nested("[*", "]", 199) + " = a",
        format!("for {} in a: pass", nested("(", ", a)", 199)),
        format!("del {}", nested("(", ", a)", 199)),
        format!("a[{}]: a", nested("(", ", a)", 199)),
    ] {
        let source = format!("{blocks}{}{expression}\n", " ".repeat(99));
        let result = kringel_compiler::compile(&source, "app.py");
        assert_eq!(result.err(), None, "{expression}");
    }
}
