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

/// Returns the line of the first such instruction in the module body.
#[allow(dead_code, reason = "not every test file needs this")]
pub fn line_of(source: &str, op: Op) -> String {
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
    let attribute = |site: u16| {
        let name = function.sites[usize::from(site)];
        &program.names[usize::try_from(name).unwrap()]
    };
    match op {
        Op::LoadConst => format!("{op:?} {a} {}", constant(program, index)),
        Op::KeywordNames => format!("{op:?} {}", constant(program, index)),
        Op::LoadGlobal | Op::StoreGlobal => format!("{op:?} {a} {}", program.globals[index]),
        Op::DeleteGlobal => format!("{op:?} {}", program.globals[index]),
        Op::GetAttr | Op::SetAttr | Op::LoadMethod => format!("{op:?} {a} {b} {}", attribute(c)),
        Op::Import | Op::DeleteAttr | Op::LoadNamespace | Op::StoreNamespace => {
            format!("{op:?} {a} {}", program.names[index])
        }
        Op::MakeFunction => format!("{op:?} {a} {}", program.functions[index].name),
        Op::LoadInt | Op::LoadSpecial | Op::JumpIfFalse | Op::JumpIfTrue | Op::JumpIfSet => {
            format!("{op:?} {a} {value}")
        }
        Op::Jump => format!("{op:?} {value}"),
        Op::PushNoExc | Op::PopExc | Op::Reraise => format!("{op:?}"),
        Op::Return | Op::CheckLocal | Op::DeleteLocal => format!("{op:?} {a}"),
        Op::Raise
        | Op::ExcInfo
        | Op::Yield
        | Op::GetLen
        | Op::MatchSequence
        | Op::MatchMapping
        | Op::Move
        | Op::MakeCell
        | Op::LoadCell
        | Op::StoreCell
        | Op::GetIter
        | Op::ForIter
        | Op::ListAppend
        | Op::SetAdd
        | Op::ListExtend
        | Op::ListToTuple
        | Op::SetUpdate
        | Op::DictUpdate
        | Op::KeywordsUpdate
        | Op::SetDefaults
        | Op::SetKeywordDefaults
        | Op::SetAnnotations => format!("{op:?} {a} {b}"),
        _ => format!("{op:?} {a} {b} {c}"),
    }
}

fn constant(program: &Program, index: usize) -> String {
    match &program.constants[index] {
        Constant::Str(text) => format!("{text:?}"),
        Constant::Float(bits) => format!("{:?}", f64::from_bits(*bits)),
        Constant::Tuple(entries) => {
            let entries = entries.iter().map(|entry| usize::try_from(*entry).unwrap());
            let entries: Vec<_> = entries.map(|entry| constant(program, entry)).collect();
            format!("({})", entries.join(", "))
        }
        other => format!("{other:?}"),
    }
}
