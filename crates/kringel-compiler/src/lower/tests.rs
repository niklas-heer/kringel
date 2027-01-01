//! Tests the instructions for names in scopes that `compile` does not support yet.
//!
//! A small walk over the statements takes the place of the missing parts. It only
//! uses names. The verifier checks the result.

#![expect(
    clippy::panic_in_result_fn,
    reason = "the walk over the statements only sees the sources in this file"
)]

use kringel_bytecode::{Function, Instruction, Op, Program};
use ruff_python_ast::{Expr, Stmt};
use ruff_text_size::{Ranged, TextSize};

use super::{Label, Lowered, Lowering};
use crate::scope::Scopes;
use crate::{CompileError, Source, check_and_parse};

fn compile(source: &str) -> Result<Program, CompileError> {
    let source = Source::new(source, "app.py");
    let module = check_and_parse(&source).unwrap();
    let scopes = Scopes::new(&source, module.suite()).unwrap();
    let mut lowering = Lowering::new(&source, &scopes, module.suite());
    walk(&mut lowering, module.suite())?;
    let main = lowering.finish_scope(TextSize::new(0))?;
    lowering.module.check_built_ins()?;
    let mut functions = vec![main];
    functions.append(&mut lowering.module.functions);
    let program = Program {
        file_name: "app.py".to_owned(),
        globals: lowering.module.globals.names,
        names: lowering.module.names.names,
        constants: Vec::new(),
        functions,
    };
    Ok(program.verify().unwrap().program().clone())
}

fn walk(lowering: &mut Lowering<'_>, body: &[Stmt]) -> Lowered {
    for statement in body {
        let position = statement.start();
        let mark = lowering.body.next_register;
        match statement {
            Stmt::Expr(node) => read(lowering, &node.value)?,
            Stmt::Assign(node) => {
                let value = lowering.push_register(position)?;
                lowering.store_name(position, name(&node.targets[0]), value)?;
            }
            Stmt::Delete(node) => lowering.delete_name(position, name(&node.targets[0]))?,
            Stmt::While(node) => {
                let mut start = Label::default();
                lowering.bind_loop(node.range(), &mut start)?;
                walk(lowering, &node.body)?;
                let test = lowering.push_register(position)?;
                lowering.jump(position, Op::JumpIfTrue, test, &mut start)?;
            }
            Stmt::FunctionDef(node) => {
                lowering.enter_scope(position, lowering.scope_of(node)?)?;
                walk(lowering, &node.body)?;
                lowering.leave_scope(position)?;
            }
            Stmt::ClassDef(node) => {
                lowering.enter_scope(position, lowering.scope_of(node)?)?;
                walk(lowering, &node.body)?;
                lowering.leave_scope(position)?;
            }
            Stmt::Global(_) | Stmt::Nonlocal(_) | Stmt::Pass(_) => {}
            other => panic!("{other:?}"),
        }
        lowering.body.next_register = mark;
    }
    Ok(())
}

fn read(lowering: &mut Lowering<'_>, expression: &Expr) -> Lowered {
    let position = expression.start();
    match expression {
        Expr::ListComp(node) => {
            read(lowering, &node.generators[0].iter)?;
            lowering.enter_comprehension(position, lowering.scope_of(node)?)?;
            read(lowering, &node.elt)?;
            lowering.leave_comprehension(position)?;
        }
        Expr::Lambda(node) => {
            let scope = lowering.scope_of(node)?;
            lowering.enter_scope(position, scope)?;
            read(lowering, &node.body)?;
            lowering.leave_scope(position)?;
        }
        Expr::Attribute(node) => {
            let site = lowering.site(position, &node.attr)?;
            let object = lowering.push_register(position)?;
            let instruction = Instruction::abc(Op::GetAttr, object, object, site);
            lowering.emit(position, instruction)?;
        }
        _ => {
            lowering.read_name(position, name(expression))?;
        }
    }
    Ok(())
}

fn name(expression: &Expr) -> &str {
    match expression {
        Expr::Name(name) => &name.id,
        other => panic!("{other:?}"),
    }
}

/// Shows the instructions, without those that return `None` at the end.
fn listing(function: &Function) -> Vec<String> {
    let (_, instructions) = function.instructions.split_last_chunk::<2>().map_or_else(
        || panic!("{function:?}"),
        |(instructions, end)| (end, instructions),
    );
    let show = |instruction: &Instruction| {
        let (op, a, b, value) = (
            instruction.op,
            instruction.a,
            instruction.b,
            instruction.value(),
        );
        match op {
            Op::CheckLocal | Op::DeleteLocal | Op::DeleteCell => format!("{op:?} {a}"),
            Op::Move | Op::MakeCell | Op::LoadCell | Op::StoreCell => format!("{op:?} {a} {b}"),
            Op::GetAttr => format!("{op:?} {a} {b} {}", instruction.c),
            Op::DeleteGlobal | Op::DeleteNamespace => format!("{op:?} {value}"),
            _ => format!("{op:?} {a} {value}"),
        }
    };
    instructions.iter().map(show).collect()
}

/// Compares the instructions of the function with this name.
fn assert_instructions(source: &str, function: &str, expected: &[&str]) {
    let program = compile(source).unwrap();
    let mut functions = program.functions.iter();
    let function = functions.find(|other| other.name == function).unwrap();
    assert_eq!(listing(function), expected, "\n{source}");
}

#[test]
fn locals_are_read_from_their_register() {
    assert_instructions(
        "def f(a):\n a\n b = 1\n b\n del b\n b\n del a",
        "f",
        &["Move 1 2", "DeleteLocal 1", "CheckLocal 1", "DeleteLocal 0"],
    );
}

#[test]
fn shared_variables_are_in_cells() {
    let source = "\
def f(a, b):
    a
    c = 1
    del c
    def g():
        nonlocal b
        a
        b = 1
        del b
        c
";
    assert_instructions(
        source,
        "f",
        &[
            "MakeCell 0 1",
            "MakeCell 1 1",
            "MakeCell 2 0",
            "LoadCell 4 0",
            "StoreCell 2 4",
            "DeleteCell 2",
        ],
    );
    assert_instructions(
        source,
        "g",
        &[
            "LoadCell 3 0",
            "StoreCell 1 3",
            "DeleteCell 1",
            "LoadCell 3 2",
        ],
    );
}

#[test]
fn global_names_have_an_index() {
    assert_instructions(
        "x\ndef f():\n global y\n y = 1\n y\n del y\n x",
        "f",
        &[
            "StoreGlobal 0 1",
            "LoadGlobal 0 1",
            "DeleteGlobal 1",
            "LoadGlobal 0 0",
        ],
    );
}

#[test]
fn a_class_body_looks_into_its_namespace_first() {
    let source = "\
def f(x, y):
    class C:
        x
        z = 1
        z
        del z
        nonlocal y
        y = 1
        y
        del y
        global w
        w
";
    assert_instructions(
        source,
        "C",
        &[
            "LoadNamespace 3 0",
            "JumpIfSet 3 1",
            "LoadCell 3 1",
            "StoreNamespace 3 1",
            "LoadNamespace 3 1",
            "JumpIfSet 3 1",
            "LoadGlobal 3 0",
            "DeleteNamespace 1",
            "StoreCell 2 3",
            "LoadNamespace 3 2",
            "JumpIfSet 3 1",
            "LoadCell 3 2",
            "DeleteCell 2",
            "LoadGlobal 3 1",
        ],
    );
}

#[test]
fn a_class_body_creates_the_cell_for_its_class() {
    let source = "class C:\n def f(self):\n  __class__";
    assert_instructions(source, "C", &["MakeCell 1 0"]);
    assert_instructions(source, "f", &["LoadCell 2 1"]);
}

#[test]
fn a_comprehension_in_a_class_body_skips_the_namespace() {
    assert_instructions(
        "def f(x):\n class C:\n  x = 1\n  y = 1\n  [x for y in y]\n  [y for x in y]",
        "C",
        &[
            "StoreNamespace 5 0",
            "StoreNamespace 5 1",
            // The first iterable.
            "LoadNamespace 5 1",
            "JumpIfSet 5 1",
            "LoadGlobal 5 0",
            // `.comprehension` is true while the comprehension runs.
            "LoadSpecial 2 2",
            "LoadCell 6 4",
            "LoadSpecial 2 0",
            "LoadNamespace 5 1",
            "JumpIfSet 5 1",
            "LoadGlobal 5 0",
            "LoadSpecial 2 2",
            "LoadGlobal 6 0",
            "LoadSpecial 2 0",
        ],
    );
}

#[test]
fn a_comprehension_starts_with_new_variables() {
    assert_instructions(
        "def f(a):\n while 1:\n  [lambda: x for x in a]",
        "f",
        &["MakeCell 1 0", "JumpIfTrue 2 -2"],
    );
    // The old value is still in the register. `z` could be read before it is set.
    assert_instructions(
        "def f(a):\n [z for x in a if z for z in a]",
        "f",
        &["LoadSpecial 2 0", "DeleteLocal 2", "CheckLocal 2"],
    );
}

#[test]
fn del_in_a_loop_unsets_a_local_for_the_next_round() {
    for (source, expected) in [
        // `x` is set before each loop.
        (" while 1:\n  x\n  del x\n  x = 1", 1),
        (
            " while 1:\n  x\n  while 1:\n   x = 1\n   del x\n   x = 1",
            1,
        ),
        (" while 1:\n  while 1:\n   x\n  del x\n  x = 1", 1),
        (" while 1:\n  x\n del x", 0),
        (" while 1:\n  x\n while 1:\n  x\n  del x\n  x = 1", 1),
        (" while 1:\n  x\n  del y\n  y = 1", 0),
        (" while 1:\n  y\n  def g():\n   x = 1\n   del x\n  x", 0),
        // The second read is safe after the check.
        (" while 1:\n  x\n  x\n  del x", 1),
        (" del x\n x = 1\n while 1:\n  x", 0),
    ] {
        let program = compile(&format!("def f(x, y):\n{source}")).unwrap();
        let mut functions = program.functions.iter();
        let function = functions.find(|function| function.name == "f").unwrap();
        let checks = listing(function)
            .iter()
            .filter(|line| line.starts_with("CheckLocal"))
            .count();
        assert_eq!(checks, expected, "\n{source}");
    }
}

#[test]
fn private_names_are_mangled() {
    let program = compile(
        "class _C:\n __x = 1\n __x\n __y__\n def f(self):\n  __g\n  self.__a\n  self.__b__",
    )
    .unwrap();
    assert_eq!(program.names, ["_C__x", "__y__", "_C__a", "__b__"]);
    assert_eq!(program.globals, ["_C__x", "__y__", "_C__g"]);
    // The name of a function stays as it is.
    let program = compile("class C:\n def __f(self, __x): pass").unwrap();
    let names = program.functions.iter().map(|function| &*function.name);
    assert!(names.eq(["<module>", "__f", "C"]));
    assert_eq!(program.functions[1].locals, ["self", "_C__x"]);
}

#[test]
fn every_attribute_instruction_has_its_own_site() {
    let program = compile("def f(a):\n a.x\n a.y\n a.x").unwrap();
    assert_eq!(program.names, ["x", "y"]);
    assert_eq!(program.functions[1].sites, [0, 1, 0]);
    assert_eq!(
        listing(&program.functions[1]),
        ["GetAttr 1 1 0", "GetAttr 1 1 1", "GetAttr 1 1 2"]
    );
}

/// The expected names come from `co_qualname` in `CPython`.
#[test]
fn qualified_names_are_those_of_cpython() {
    let source = "\
lambda: 1
[lambda: 1 for x in y]
class A:
    lambda: 1
    class B:
        def f(self):
            def g(): pass
            lambda: 1
            [lambda: 1 for x in y]
            global h, D
            def h():
                def i(): pass
            class D:
                def j(self): pass
    global k, __l
    def k(): pass
    def __l(): pass
    def __m(): pass
"
    // The walk above can only read names.
    .replace("lambda: 1", "lambda: z");
    let program = compile(&source).unwrap();
    let mut names: Vec<_> = program
        .functions
        .iter()
        .map(|function| &*function.qualified_name)
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "<lambda>",
            "<lambda>",
            "<module>",
            "A",
            "A.<lambda>",
            "A.B",
            "A.B.f",
            "A.B.f.<locals>.<lambda>",
            "A.B.f.<locals>.<lambda>",
            "A.B.f.<locals>.g",
            "A.__m",
            "D",
            "D.j",
            "__l",
            "h",
            "h.<locals>.i",
            "k",
        ]
    );
}

#[test]
fn parameters_are_counted() {
    let program = compile("def f(a, /, b, *c, d, e, **g): pass\nlambda x: x").unwrap();
    let f = &program.functions[1];
    assert_eq!((f.positional_only, f.positional, f.keyword_only), (1, 2, 2));
    assert_eq!((f.has_rest, f.has_keywords), (true, true));
    assert_eq!(f.locals, ["a", "b", "d", "e", "c", "g"]);
    assert_eq!(program.functions[2].positional, 1);
}

/// Without the class, this would be the error for a missing built-in name.
#[test]
fn a_class_body_can_set_a_name_that_kringel_does_not_have() {
    for source in [
        "class C:\n eval = 1\n eval",
        "class C:\n while 1:\n  eval\n  eval = 1",
    ] {
        assert!(compile(source).is_ok(), "{source}");
    }
    for source in [
        "class C:\n eval",
        "class C:\n eval = 1\nclass D:\n eval",
        "class C:\n eval = 1\n def f(self): eval",
    ] {
        let error = compile(source).unwrap_err();
        assert_eq!(
            error.message, "the built-in name 'eval' is not supported yet",
            "{source}"
        );
    }
}

#[test]
fn debug_cannot_be_assigned_or_deleted() {
    for (source, message) in [
        ("__debug__ = 1", "cannot assign to __debug__"),
        ("del __debug__", "cannot delete __debug__"),
        (
            "class C:\n def f(self):\n  __debug__ = 1",
            "cannot assign to __debug__",
        ),
    ] {
        assert_eq!(compile(source).unwrap_err().message, message);
    }
}
