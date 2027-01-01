//! Checks the instructions for statements.
//!
//! `compile` also runs the verifier on every program here.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

mod common;
mod listing;

use std::fmt::Write;

use common::{describe, error, python};
use kringel_bytecode::Op;
use kringel_compiler::{CompileErrorKind, compile};
use listing::{assert_instructions, function, program};

#[test]
fn targets_are_assigned_from_left_to_right() {
    assert_instructions(
        "def f(a, b):\n a.x = b\n a[b] = 1",
        "f",
        &["SetAttr 0 1 x", "LoadInt 2 1", "SetItem 0 1 2"],
    );
    // The value is evaluated once and before the targets.
    assert_instructions(
        "def f(a, b):\n a().x = b.y[1] = c = a(1)",
        "f",
        &[
            "Move 3 0",
            "LoadInt 4 1",
            "Call 3 3 1",
            "Move 4 0",
            "Call 4 4 0",
            "SetAttr 4 3 x",
            "GetAttr 4 1 y",
            "LoadInt 5 1",
            "SetItem 4 5 3",
            "Move 2 3",
        ],
    );
    // A target can change a local that is also the value.
    assert_instructions(
        "def f(a, b):\n a = b[a] = a",
        "f",
        &["Move 2 0", "Move 0 2", "SetItem 1 0 2"],
    );
    assert_instructions(
        "def f(a, b):\n a = b.x = b",
        "f",
        &["Move 0 1", "SetAttr 1 1 x"],
    );
    assert_instructions(
        "def f(a, b):\n a[(a := b)] = 1",
        "f",
        &["LoadInt 2 1", "Move 3 0", "Move 0 1", "SetItem 3 0 2"],
    );
    // `__a` and `_C__a` are the same variable in the class `C`.
    assert_instructions(
        "class C:\n def f(__a, b): _C__a = b[__a] = __a",
        "f",
        &["Move 2 0", "Move 0 2", "SetItem 1 0 2"],
    );
}

#[test]
fn a_sequence_is_unpacked_into_neighbouring_registers() {
    // They can be the ones of the targets.
    assert_instructions("def f(a, b, c):\n b, c = a", "f", &["Unpack 1 0 2"]);
    assert_instructions("def f(a, b, c):\n b, c = b", "f", &["Unpack 1 1 2"]);
    assert_instructions(
        "def f(a):\n [b] = a\n return b",
        "f",
        &["Unpack 1 0 1", "Return 1"],
    );
    assert_instructions(
        "def f(a, b, c):\n (b, c), a = b, 1",
        "f",
        &["Unpack 1 1 2", "LoadInt 0 1"],
    );
    // The next target still needs the value.
    assert_instructions(
        "def f(a, b):\n a, b = b.x = a",
        "f",
        &["Move 2 0", "Unpack 0 2 2", "SetAttr 1 2 x"],
    );
    // These are in another order, not next to each other, or not all plain locals.
    assert_instructions(
        "def f(a, b, c):\n b, a = c",
        "f",
        &["Unpack 3 2 2", "Move 1 3", "Move 0 4"],
    );
    assert_instructions(
        "def f(a, b, c):\n a, c = b",
        "f",
        &["Unpack 3 1 2", "Move 0 3", "Move 2 4"],
    );
    assert_instructions(
        "def f(a, b):\n a, a = b",
        "f",
        &["Unpack 2 1 2", "Move 0 2", "Move 0 3"],
    );
    assert_instructions(
        "def f(a, b, c):\n a, b.x = c",
        "f",
        &["Unpack 3 2 2", "Move 0 3", "SetAttr 1 4 x"],
    );
    assert_instructions(
        "def f(a, b):\n def g(): return b\n a, b = a",
        "f",
        &[
            "MakeCell 1 1",
            "MakeFunction 2 g",
            "SetClosure 2 1 1",
            "Unpack 3 0 2",
            "Move 0 3",
            "StoreCell 1 4",
        ],
    );
    assert_instructions(
        "x, [y, z] = w",
        "<module>",
        &[
            "LoadGlobal 0 w",
            "Unpack 1 0 2",
            "StoreGlobal 1 x",
            "Unpack 3 2 2",
            "StoreGlobal 3 y",
            "StoreGlobal 4 z",
        ],
    );
    // The first number counts the targets before the star in steps of 256.
    assert_instructions(
        "def f(a):\n b, *c, d, e = a",
        "f",
        &[
            "UnpackRest 5 0 258",
            "Move 1 5",
            "Move 2 6",
            "Move 3 7",
            "Move 4 8",
        ],
    );
    assert_instructions(
        "def f(a):\n [*a.x] = a",
        "f",
        &["UnpackRest 1 0 0", "SetAttr 0 1 x"],
    );
    assert_instructions("def f(a):\n () = a", "f", &["Unpack 1 0 0"]);
}

#[test]
fn values_are_assigned_to_as_many_targets_without_a_tuple() {
    // All values are evaluated before the first target changes.
    assert_instructions(
        "def f(a, b):\n a, b = b, a",
        "f",
        &["Move 2 0", "Move 0 1", "Move 1 2"],
    );
    assert_instructions(
        "def f(a, b):\n [a, b] = (b, a + b)",
        "f",
        &["Add 2 0 1", "Move 0 1", "Move 1 2"],
    );
    assert_instructions(
        "def f(a, b, c):\n a, b, c = c, a, b",
        "f",
        &["Move 3 0", "Move 4 1", "Move 0 2", "Move 1 3", "Move 2 4"],
    );
    assert_instructions(
        "x, y = y, x",
        "<module>",
        &[
            "LoadGlobal 0 y",
            "LoadGlobal 1 x",
            "StoreGlobal 0 x",
            "StoreGlobal 1 y",
        ],
    );
    assert_instructions("def f(a, b):\n a, b = a, b\n () = ()", "f", &[]);
    // Constants go straight to their target.
    assert_instructions(
        "def f(a):\n b, c, a.x = 1, a, 'd'",
        "f",
        &[
            "LoadInt 1 1",
            "Move 2 0",
            "LoadConst 3 \"d\"",
            "SetAttr 0 3 x",
        ],
    );
    // A target can use the ones before it, but the values cannot.
    assert_instructions(
        "def f(a, i):\n a[i], i = i, a[i]",
        "f",
        &["GetItem 2 0 1", "SetItem 0 1 1", "Move 1 2"],
    );
    assert_instructions(
        "def f(a, i):\n i, a[i] = a[i], i",
        "f",
        &["GetItem 2 0 1", "Move 3 1", "Move 1 2", "SetItem 0 1 3"],
    );
    // A target can change the local that it gets.
    assert_instructions(
        "def f(a, b):\n a[(b := 1)], a = b, 2",
        "f",
        &["Move 2 1", "LoadInt 1 1", "SetItem 0 1 2", "LoadInt 0 2"],
    );
    // A later value can change a local too.
    assert_instructions(
        "def f(a, b):\n b, c = a, (a := 1)",
        "f",
        &["Move 3 0", "LoadInt 0 1", "Move 1 3", "Move 2 0"],
    );
    assert_instructions(
        "class C:\n def f(__a, b): b, c = __a, (_C__a := 1)",
        "f",
        &["Move 3 0", "LoadInt 0 1", "Move 1 3", "Move 2 0"],
    );
    assert_instructions(
        "def f(a, b, c):\n (a, b), c = c, a",
        "f",
        &["Move 3 0", "Unpack 0 2 2", "Move 2 3"],
    );
    // These need the tuple.
    for source in [
        "def f(a, b):\n a, b = b, a, 1",
        "def f(a, b):\n a, b = *b, a",
        "def f(a, b):\n a, *b = b, a",
        "def f(a, b):\n a, b = {b, a}",
        "def f(a, b):\n c = a, b = b, a",
    ] {
        let program = program(source);
        let mut instructions = function(&program, "f").instructions.iter();
        assert!(
            instructions.any(|next| matches!(next.op, Op::Unpack | Op::UnpackRest)),
            "{source}"
        );
    }
}

#[test]
fn an_augmented_assignment_reads_its_target_first() {
    assert_instructions("def f(a, b):\n a += b", "f", &["InPlaceAdd 0 0 1"]);
    assert_instructions(
        "x -= y",
        "<module>",
        &[
            "LoadGlobal 0 x",
            "LoadGlobal 1 y",
            "InPlaceSub 0 0 1",
            "StoreGlobal 0 x",
        ],
    );
    // The right side can change the local.
    assert_instructions(
        "def f(a):\n a += (a := 1)",
        "f",
        &["Move 1 0", "LoadInt 0 1", "InPlaceAdd 0 1 0"],
    );
    // `__a` and `_C__a` are the same variable in the class `C`.
    assert_instructions(
        "class C:\n def f(__a): __a += (_C__a := 1)",
        "f",
        &["Move 1 0", "LoadInt 0 1", "InPlaceAdd 0 1 0"],
    );
    assert_instructions(
        "class C:\n def f(__a): __a.x += (_C__a := 1)",
        "f",
        &[
            "Move 1 0",
            "GetAttr 2 1 x",
            "LoadInt 0 1",
            "InPlaceAdd 2 2 0",
            "SetAttr 1 2 x",
        ],
    );
    assert_instructions(
        "def f(a, b):\n a.x *= b",
        "f",
        &["GetAttr 2 0 x", "InPlaceMul 2 2 1", "SetAttr 0 2 x"],
    );
    assert_instructions(
        "def f(a, b, c):\n a[b] /= c",
        "f",
        &["GetItem 3 0 1", "InPlaceTrueDiv 3 3 2", "SetItem 0 1 3"],
    );
    // The object and the index are evaluated once.
    assert_instructions(
        "def f(a):\n a()[a(1)] |= a(2)",
        "f",
        &[
            "Move 1 0",
            "Call 1 1 0",
            "Move 2 0",
            "LoadInt 3 1",
            "Call 2 2 1",
            "GetItem 3 1 2",
            "Move 4 0",
            "LoadInt 5 2",
            "Call 4 4 1",
            "InPlaceOr 3 3 4",
            "SetItem 1 2 3",
        ],
    );
    assert_instructions(
        "def f(a, b):\n a[b] += (a := (b := 1))",
        "f",
        &[
            "Move 2 0",
            "Move 3 1",
            "GetItem 4 2 3",
            "LoadInt 0 1",
            "Move 1 0",
            "InPlaceAdd 4 4 0",
            "SetItem 2 3 4",
        ],
    );
}

#[test]
fn annotations_are_stored_in_modules_and_classes() {
    // The annotation comes after the value.
    assert_instructions(
        "x: y = 1",
        "<module>",
        &[
            "BuildDict 0 0 0",
            "StoreGlobal 0 __annotations__",
            "LoadInt 0 1",
            "StoreGlobal 0 x",
            "LoadGlobal 0 y",
            "LoadGlobal 1 __annotations__",
            "LoadConst 2 \"x\"",
            "SetItem 1 2 0",
        ],
    );
    assert_instructions(
        "x: y",
        "<module>",
        &[
            "BuildDict 0 0 0",
            "StoreGlobal 0 __annotations__",
            "LoadGlobal 0 y",
            "LoadGlobal 1 __annotations__",
            "LoadConst 2 \"x\"",
            "SetItem 1 2 0",
        ],
    );
    // Only simple names are stored.
    assert_instructions(
        "(x): y",
        "<module>",
        &[
            "BuildDict 0 0 0",
            "StoreGlobal 0 __annotations__",
            "LoadGlobal 0 y",
        ],
    );
    assert_instructions(
        "x.y: z = 1",
        "<module>",
        &[
            "BuildDict 0 0 0",
            "StoreGlobal 0 __annotations__",
            "LoadInt 0 1",
            "LoadGlobal 1 x",
            "SetAttr 1 0 y",
            "LoadGlobal 0 z",
        ],
    );
    // The parts of a target without a value are evaluated too.
    assert_instructions(
        "x[y]: z",
        "<module>",
        &[
            "BuildDict 0 0 0",
            "StoreGlobal 0 __annotations__",
            "LoadGlobal 0 x",
            "LoadGlobal 0 y",
            "LoadGlobal 0 z",
        ],
    );
    assert_instructions(
        "class C:\n x: y",
        "C",
        &[
            "LoadNamespace 1 __name__",
            "JumpIfSet 1 1",
            "LoadGlobal 1 __name__",
            "StoreNamespace 1 __module__",
            "LoadConst 1 \"C\"",
            "StoreNamespace 1 __qualname__",
            "LoadNamespace 1 __annotations__",
            "JumpIfSet 1 2",
            "BuildDict 1 1 0",
            "StoreNamespace 1 __annotations__",
            "LoadNamespace 1 y",
            "JumpIfSet 1 1",
            "LoadGlobal 1 y",
            "LoadNamespace 2 __annotations__",
            "JumpIfSet 2 1",
            "LoadGlobal 2 __annotations__",
            "LoadConst 3 \"x\"",
            "SetItem 2 3 1",
        ],
    );
    // A function evaluates no annotations of variables.
    assert_instructions(
        "def f(a):\n b: c = 1\n a.x: c\n a[b]: c\n return b",
        "f",
        &["LoadInt 1 1", "Return 1"],
    );
}

/// Prints if the function `f` is a generator or coroutine.
const SUSPENDS: &str = "\
import sys
def suspends(source):
    names = {}
    exec(source, names)
    return str(names['f'].__code__.co_flags & 0x2a0 != 0)
print(*map(suspends, sys.stdin.read().split('\\0')), sep='\\0', end='')
";

/// Python does not evaluate the annotations of variables in a function. But a `yield`
/// in there still turns the function into a generator.
#[test]
fn an_annotation_that_is_not_evaluated_can_make_a_function_a_generator() {
    let sources = [
        "def f(): x: (yield)",
        "def f(): x: (yield) = 1",
        "def f(): x: (yield from y)",
        "def f(): x: (await y)",
        "def f(): (x): (yield)",
        "def f(): x.y: (yield)",
        "def f(): x[y]: z[(yield)]",
        "def f(): x: f'{(yield)}'",
        "def f(): x: f'{y:{(yield)}}'",
        "def f(): x: [y for y in (yield)]",
        "def f(): x: (y for y in (yield))",
        "def f(): x: (lambda y=(yield): y)",
        "def f(): x: (lambda *, y=(yield): y)",
        "def f(): x: [y async for y in z]",
        "def f(): x: {y: y async for y in z}",
        "def f(): x: [y for x in z async for y in x]",
        "def f():\n if 0: x: (yield)",
        "def f():\n return\n x: (yield)",
        "def f():\n return\n (yield)",
        "def f():\n while 1: pass\n else: (yield)",
        // The body of another function does not count.
        "def f(): x: y",
        "def f(): x: (lambda: (yield))",
        "def f(): x: (lambda: (yield from y))",
        "def f(): x: (y async for y in z)",
        "def f(): x: (await y for y in z)",
        "def f():\n class C:\n  x: y",
    ];
    for (source, suspends) in sources.iter().zip(python(SUSPENDS, &sources)) {
        match compile(source, "app.py") {
            Ok(program) => {
                let function = program
                    .program()
                    .functions
                    .iter()
                    .find(|f| f.name == "f")
                    .unwrap();
                assert_eq!(
                    function.kind == kringel_bytecode::FunctionKind::Generator,
                    suspends == "True",
                    "{source}"
                );
            }
            Err(error) => {
                assert!(
                    source.contains("yield from")
                        || source.contains("await")
                        || source.contains("async"),
                    "{source}"
                );
                assert_eq!(error.kind, CompileErrorKind::Unsupported);
            }
        }
    }
    for source in [
        "yield 1",
        "class C: yield",
        "def f(): [(yield) for x in y]",
        "def f(): ((yield) for x in y)",
    ] {
        assert_eq!(error(source).kind, CompileErrorKind::Syntax);
    }
}

/// Compiles each source and prints the error, or nothing.
const ERRORS: &str = "\
import sys
def check(source):
    try:
        compile(source, 'app.py', 'exec')
    except SyntaxError as error:
        return f'line {error.lineno}: {type(error).__name__}: {error.msg}'
    return ''
print(*map(check, sys.stdin.read().split('\\0')), sep='\\0', end='')
";

#[test]
fn an_annotated_target_cannot_start_with_parentheses() {
    let sources = [
        "(a)[1]: 2",
        "(a).x: 2",
        "(a).x: 2 = 3",
        "((a)).x: 2",
        "(a.b).x: 2",
        "(a[0])[1]: 2",
        "(a).x.y: 2",
        "(a)(1).x: 2",
        "((a)[1]).x: 2",
        "((a())[1]).x: 2",
        "\n(\na).x: 2",
        "(__debug__).x: 2",
        "def f():\n (a).x: 2",
        // Python allows these.
        "(a): 2",
        "(a.x): 2",
        "(a[1]): 2",
        "((a.x)): 2",
        "(((a).x)): 2",
        "((a().b).x): 2",
        "(\n(a).x): 2",
        "(a()).x: 2",
        "((a)(1)).x: 2",
        "(a, b)[0]: 2",
        "(a + b).x: 2",
        "('a').x: 2",
        "(1).x: 2",
        "(None).x: 2",
        "[(a)][0]: 2",
        "a[(b)]: 2",
        "a((b)).x: 2",
    ];
    for (source, expected) in sources.iter().zip(python(ERRORS, &sources)) {
        let result = compile(source, "app.py");
        let actual = result.map_or_else(|error| describe(&error), |_| String::new());
        assert_eq!(actual, expected, "\n{source}");
    }
}

#[test]
fn each_kind_of_target_can_be_deleted() {
    assert_instructions("def f(a):\n del a", "f", &["DeleteLocal 0"]);
    assert_instructions("del x", "<module>", &["DeleteGlobal x"]);
    assert_instructions(
        "def f(a, b):\n del a.x, a[b]",
        "f",
        &["DeleteAttr 0 x", "DeleteItem 0 1 0"],
    );
    assert_instructions(
        "def f(a, b):\n del (a, [b.x]), ()",
        "f",
        &["DeleteLocal 0", "DeleteAttr 1 x"],
    );
    assert_instructions(
        "def f(a):\n del a[(a := 1)]",
        "f",
        &["Move 1 0", "LoadInt 0 1", "DeleteItem 1 0 0"],
    );
}

#[test]
fn an_assertion_creates_its_message_only_if_it_fails() {
    assert_instructions(
        "def f(a):\n assert a",
        "f",
        &["JumpIfTrue 0 1", "RaiseAssertion 0 0 0"],
    );
    assert_instructions(
        "def f(a, b):\n assert a or b, a()",
        "f",
        &[
            "JumpIfTrue 0 4",
            "JumpIfTrue 1 3",
            "Move 2 0",
            "Call 2 2 0",
            "RaiseAssertion 2 1 0",
        ],
    );
}

#[test]
fn a_for_loop_keeps_its_iterator_in_a_register() {
    assert_instructions(
        "def f(a):\n for b in a:\n  a(b)",
        "f",
        &[
            "GetIter 2 0",
            "ForIter 1 2",
            "Jump 4",
            "Move 3 0",
            "Move 4 1",
            "Call 3 3 1",
            "Jump -6",
        ],
    );
    assert_instructions(
        "for x in y: pass",
        "<module>",
        &[
            "LoadGlobal 0 y",
            "GetIter 0 0",
            "ForIter 1 0",
            "Jump 2",
            "StoreGlobal 1 x",
            "Jump -4",
        ],
    );
    // The iterator has its own register, because the body can change `a`.
    assert_instructions(
        "def f(a):\n for a in a: pass\n return a",
        "f",
        &[
            "GetIter 1 0",
            "ForIter 0 1",
            "Jump 1",
            "Jump -3",
            "Return 0",
        ],
    );
}

#[test]
fn break_and_continue_leave_a_round_of_a_for_loop() {
    // `break` skips the `else`.
    assert_instructions(
        "def f(a, b):\n for c in a:\n  if b: continue\n  if c: break\n  b()\n else:\n  a()\n return b",
        "f",
        &[
            "GetIter 3 0",
            "ForIter 2 3",
            "Jump 5",
            "JumpIfTrue 1 -3",
            "JumpIfTrue 2 5",
            "Move 4 1",
            "Call 4 4 0",
            "Jump -7",
            "Move 3 0",
            "Call 3 3 0",
            "Return 1",
        ],
    );
    assert_instructions(
        "def f(a, b):\n for c in a:\n  if not b: continue\n  elif c: break\n  elif b: c()\n  else: continue",
        "f",
        &[
            "GetIter 3 0",
            "ForIter 2 3",
            "Jump 8",
            "JumpIfFalse 1 -3",
            "JumpIfTrue 2 6",
            "JumpIfFalse 1 3",
            "Move 4 2",
            "Call 4 4 0",
            "Jump 1",
            "Jump -9",
            "Jump -10",
        ],
    );
    // Every operand of the test can decide.
    assert_instructions(
        "def f(a, b):\n while a:\n  if a and b: continue\n  if a or b: break\n  else: b()",
        "f",
        &[
            "JumpIfFalse 0 7",
            "JumpIfFalse 0 1",
            "JumpIfTrue 1 4",
            "JumpIfTrue 0 4",
            "JumpIfTrue 1 3",
            "Move 2 1",
            "Call 2 2 0",
            "JumpIfTrue 0 -7",
        ],
    );
    // A `break` in the `else` belongs to the loop outside.
    assert_instructions(
        "def f(a):\n for b in a:\n  for c in b: pass\n  else: break\n return a",
        "f",
        &[
            "GetIter 3 0",
            "ForIter 1 3",
            "Jump 5",
            "GetIter 4 1",
            "ForIter 2 4",
            "Jump 1",
            "Jump -3",
            "Jump 0",
            "Return 0",
        ],
    );
    assert_instructions(
        "def f(a):\n for b in a: return b",
        "f",
        &["GetIter 2 0", "ForIter 1 2", "Jump 1", "Return 1"],
    );
}

#[test]
fn the_items_of_a_for_loop_can_go_to_any_target() {
    assert_instructions(
        "def f(a, b):\n for a.x in b: pass",
        "f",
        &[
            "GetIter 2 1",
            "ForIter 3 2",
            "Jump 2",
            "SetAttr 0 3 x",
            "Jump -4",
        ],
    );
    assert_instructions(
        "def f(a, b):\n for a[b] in b: pass",
        "f",
        &[
            "GetIter 2 1",
            "ForIter 3 2",
            "Jump 2",
            "SetItem 0 1 3",
            "Jump -4",
        ],
    );
    assert_instructions(
        "def f(a):\n for b, *c in a: pass",
        "f",
        &[
            "GetIter 3 0",
            "ForIter 4 3",
            "Jump 4",
            "UnpackRest 5 4 256",
            "Move 1 5",
            "Move 2 6",
            "Jump -6",
        ],
    );
}

/// Counts the checks in the function `f`.
fn checks(source: &str) -> usize {
    let program = program(source);
    let instructions = &function(&program, "f").instructions;
    let checks = instructions.iter().filter(|next| next.op == Op::CheckLocal);
    checks.count()
}

#[test]
fn locals_are_checked_only_if_they_can_be_unset() {
    for (body, expected) in [
        // The loop variable stays unset if there are no items.
        (" for x in a: pass\n return x", 1),
        (" for x in a: print(x)", 0),
        (" for x in a: pass\n else: return x", 1),
        (" for x, y in a: print(x, y)\n print(x, y)", 2),
        (" x = 1\n for x in a: pass\n return x", 0),
        (" for y in a: x = 1\n return x", 1),
        (" for y in a: pass\n else: x = 1\n return x", 0),
        (" for y in a:\n  if y: break\n else: x = 1\n return x", 1),
        (
            " for y in a:\n  x = 1\n  if y: break\n else: x = 1\n return x",
            0,
        ),
        // Only the first `break` has the value.
        (
            " for y in a:\n  if y:\n   x = 1\n   break\n  if a: break\n else: x = 1\n return x",
            1,
        ),
        (
            " for y in a:\n  if y: continue\n  x = 1\n  print(x)\n return x",
            1,
        ),
        // The second round can read what the first one deleted.
        (" x = 1\n for y in a:\n  print(x)\n  del x", 1),
        (" x = 1\n while a:\n  print(x)\n  if a: del x", 1),
        // Deleting checks on its own.
        (" x = 1\n del x\n return x", 1),
        (" del x\n x = 1\n return x", 0),
        (" x = 1\n if a: del x\n return x", 1),
        (" x = 1\n for a.y in a: del x\n print(x)", 1),
        // An assignment in an expression may not run.
        (" print(x := 1)\n return x", 0),
        (" a and (x := 1)\n return x", 1),
        (" (x := a) and a\n return x", 0),
        (" if a and (x := 1): return x", 0),
        (" if a or (x := 1): return x", 1),
        (" a < 1 < (x := 1)\n return x", 1),
        (" a < (x := 1) < 1\n return x", 0),
        (" a((x := 1) if a else 1)\n return x", 1),
        (" while (x := a): print(x)\n return x", 0),
        // The message runs only if the assertion fails.
        (" assert a, (x := 1)\n return x", 1),
        (" assert (x := a)\n return x", 0),
        (" x += 1\n return x", 1),
        (" x.y += x\n x = 1", 1),
        (" x: int\n return x", 1),
        (" x: int = 1\n return x", 0),
        (" print(f'{x}{x}')\n x = 1", 1),
    ] {
        assert_eq!(checks(&format!("def f(a):\n{body}\n")), expected, "{body}");
    }
}

/// The compiler keeps a bit for each local, and 64 of them share a number.
#[test]
fn each_of_many_locals_is_checked_on_its_own() {
    for unset in [0, 1, 63, 64, 65, 127, 128, 129] {
        let mut source = "def f(a):\n if a:\n  pass".to_owned();
        for local in 0..130 {
            let indent = if local == unset {
                "\n if a:\n  "
            } else {
                "\n "
            };
            write!(source, "{indent}x{local} = a").unwrap();
        }
        for local in 0..130 {
            write!(source, "\n x{local}").unwrap();
        }
        let program = program(&source);
        let instructions = &function(&program, "f").instructions;
        let checks = instructions.iter().filter(|next| next.op == Op::CheckLocal);
        let checked: Vec<_> = checks.map(|check| check.a).collect();
        assert_eq!(checked, [unset + 1]);
    }
}

#[test]
fn each_part_of_a_statement_has_the_line_of_cpython() {
    for (source, expected) in [
        // The call has the line of the name of the method.
        ("a = (b\n.c\n.d(\n1))", &[1, 2, 3, 4, 3, 1][..]),
        ("a[\n1\n] = \\\nb", &[4, 1, 2, 1]),
        ("a += (\n1\n+\n2)", &[1, 2, 4, 2, 1]),
        ("a.b\\\n.c += (\n1)", &[1, 2, 3, 1, 2, 1]),
        ("for a in (\nb): pass", &[2, 1, 2, 1]),
        ("assert (\na), (\nb)", &[2, 3, 2, 1]),
        ("x = [\n1,\na]", &[2, 3, 1]),
    ] {
        let program = program(source);
        let lines = &program.functions[0].lines;
        // The program itself returns in line 1.
        let mut lines: Vec<_> = lines.iter().map(|entry| entry.line).collect();
        lines.dedup();
        assert_eq!(lines, expected, "{source}");
    }
}

#[test]
fn shared_cleanup_grows_linearly_and_limits_nesting() {
    fn nested(depth: usize) -> String {
        let mut source = String::from("def f(x):\n");
        for level in 1..=depth {
            writeln!(source, "{:level$}try:", "").unwrap();
        }
        writeln!(source, "{:depth$} return x()", "").unwrap();
        for level in (1..=depth).rev() {
            writeln!(source, "{:level$}finally: cleanup()", "").unwrap();
        }
        source
    }
    for depth in [1, 10, 20] {
        let compiled = program(&nested(depth));
        let code = function(&compiled, "f");
        let calls = code
            .instructions
            .iter()
            .filter(|ins| ins.op == Op::Call)
            .count();
        assert_eq!(calls, depth + 1);
        assert!(code.instructions.len() < 20 * depth + 5);
    }
    let too_deep = nested(22);
    let bare = "try: pass\nexcept: pass\nexcept ValueError: pass";
    let cases = [too_deep.as_str(), bare];
    let actual = cases.map(|source| describe(&error(source)));
    assert_eq!(actual.as_slice(), python(common::ERRORS, &cases));
}

#[test]
fn each_context_manager_counts_as_one_block() {
    let source = |count| format!("with {}: pass", vec!["m"; count].join(", "));
    let compiled = program(&source(21));
    let bindings = compiled.functions[0]
        .instructions
        .iter()
        .filter(|ins| ins.op == Op::BindSpecial)
        .count();
    assert_eq!(bindings, 42);
    let too_deep = source(22);
    assert_eq!(
        [describe(&error(&too_deep))].as_slice(),
        python(common::ERRORS, &[&too_deep])
    );
}

#[test]
fn imports_check_full_paths_and_bind_aliases_in_order() {
    assert_instructions(
        "import pkg.child, pkg.child as t\nfrom pkg.child import answer as n, other",
        "<module>",
        &[
            "Import 0 pkg.child",
            "Import 0 pkg",
            "StoreGlobal 0 pkg",
            "Import 0 pkg.child",
            "StoreGlobal 0 t",
            "Import 0 pkg.child",
            "LoadConst 1 \"answer\"",
            "ImportFrom 1 0 1",
            "StoreGlobal 1 n",
            "LoadConst 1 \"other\"",
            "ImportFrom 1 0 1",
            "StoreGlobal 1 other",
        ],
    );
    assert_instructions(
        "def f():\n import tools as t\n from t import item as value\n return value",
        "f",
        &[
            "Import 2 tools",
            "Move 0 2",
            "Import 2 t",
            "LoadConst 3 \"item\"",
            "ImportFrom 3 2 3",
            "Move 1 3",
            "Return 1",
        ],
    );
}
