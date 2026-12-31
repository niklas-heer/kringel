//! Shows the instructions of a compiled function with the names that they use.

use kringel_bytecode::{Constant, Function, Instruction, Op, Program};
use kringel_compiler::compile;

/// Compiles a source. This includes the checks of the verifier.
pub fn program(source: &str) -> Program {
    match compile(source, "app.py") {
        Ok(program) => program.program().clone(),
        Err(error) => panic!("{error}\n{source}"),
    }
}

/// Returns the first function with this name.
pub fn function<'program>(program: &'program Program, name: &str) -> &'program Function {
    let mut functions = program.functions.iter();
    functions.find(|function| function.name == name).unwrap()
}

/// Compares the instructions of the function with this name, without those that
/// return `None` at the end.
///
/// Registers are plain numbers. Jumps show their distance.
pub fn assert_instructions(source: &str, name: &str, expected: &[&str]) {
    let program = program(source);
    let function = function(&program, name);
    let mut lines: Vec<_> = function
        .instructions
        .iter()
        .map(|instruction| show(&program, function, *instruction))
        .collect();
    if let [.., none, end] = lines.as_slice()
        && none.starts_with("LoadSpecial")
        && none.ends_with(" 0")
        && end.starts_with("Return")
    {
        lines.truncate(lines.len() - 2);
    }
    assert_eq!(lines, expected, "\n{source}");
}

fn show(program: &Program, function: &Function, instruction: Instruction) -> String {
    let Instruction { op, a, b, c } = instruction;
    let value = instruction.value();
    let index = usize::try_from(value).unwrap_or_default();
    match op {
        Op::LoadConst => match &program.constants[index] {
            Constant::Str(text) => format!("{op:?} {a} {text:?}"),
            other => format!("{op:?} {a} {other:?}"),
        },
        Op::LoadGlobal | Op::StoreGlobal => format!("{op:?} {a} {}", program.globals[index]),
        Op::LoadNamespace | Op::StoreNamespace => format!("{op:?} {a} {}", program.names[index]),
        Op::MakeFunction => format!("{op:?} {a} {}", program.functions[index].name),
        Op::LoadInt | Op::LoadSpecial | Op::JumpIfFalse | Op::JumpIfTrue | Op::JumpIfSet => {
            format!("{op:?} {a} {value}")
        }
        Op::Jump => format!("{op:?} {value}"),
        Op::Return | Op::CheckLocal | Op::DeleteLocal => format!("{op:?} {a}"),
        Op::Move
        | Op::MakeCell
        | Op::LoadCell
        | Op::StoreCell
        | Op::GetIter
        | Op::ForIter
        | Op::ListAppend
        | Op::SetAdd
        | Op::ListExtend
        | Op::ListToTuple
        | Op::KeywordsUpdate
        | Op::SetDefaults
        | Op::SetKeywordDefaults
        | Op::SetAnnotations => format!("{op:?} {a} {b}"),
        _ => {
            assert!(function.sites.is_empty(), "attributes have names too");
            format!("{op:?} {a} {b} {c}")
        }
    }
}
