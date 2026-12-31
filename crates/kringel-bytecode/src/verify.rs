//! Checks that a program is safe to run.
//!
//! The engine reads registers, tables and instructions without checking them
//! again. A rule that is missing here becomes invalid memory access there.

use crate::{Constant, Function, Instruction, LineEntry, LoadError, Op, Program};

/// A program that follows every rule the engine relies on.
///
/// Only [`Program::verify`] and [`load`] create one.
///
/// The checks leave four things to the engine:
///
/// - A register can be read before anything sets it.
/// - An operand that an instruction does not use can have any value. Do not
///   turn it into a register or an index.
/// - For a [`Op::Call`] without arguments, `b + 1` can equal `registers`. There
///   is no register to read at that position.
/// - The number of arguments in a [`Op::Call`] is not compared with the
///   parameters of the called function, which is only known at run time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedProgram(Program);

impl VerifiedProgram {
    #[must_use]
    pub const fn program(&self) -> &Program {
        &self.0
    }

    /// Writes the compiled file, which [`load`] reads.
    ///
    /// The format cannot hold a list or text with more than `u32::MAX` entries or
    /// bytes. A longer one produces an invalid file.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.to_bytes()
    }
}

/// Reads a compiled file and checks it.
///
/// # Errors
///
/// Returns an error if the bytes are not a complete file in the current format,
/// or if the program breaks a rule that the engine relies on.
pub fn load(bytes: &[u8]) -> Result<VerifiedProgram, LoadError> {
    Program::from_bytes(bytes)?.verify()
}

impl Program {
    /// Checks every rule that the engine relies on.
    ///
    /// # Errors
    ///
    /// Returns [`LoadError::Invalid`] for the first broken rule.
    pub fn verify(self) -> Result<VerifiedProgram, LoadError> {
        check_program(&self).map_err(LoadError::Invalid)?;
        Ok(VerifiedProgram(self))
    }
}

/// The error says which rule is broken.
type Check = Result<(), String>;

fn check_program(program: &Program) -> Check {
    let module = program.functions.first().ok_or("there is no module body")?;
    ensure(module.parameters == 0, "the module body has parameters")?;
    for (index, constant) in program.constants.iter().enumerate() {
        check_constant(constant).map_err(|reason| format!("constant {index} {reason}"))?;
    }
    for (index, function) in program.functions.iter().enumerate() {
        check_function(program, function)
            .map_err(|reason| format!("function {index} {:?}{reason}", function.name))?;
    }
    Ok(())
}

fn check_constant(constant: &Constant) -> Check {
    match constant {
        Constant::Str(_) => Ok(()),
        Constant::Int(text) => {
            let digits = text.strip_prefix('-').unwrap_or(text);
            ensure(
                !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()),
                "is not an integer",
            )
        }
    }
}

fn check_function(program: &Program, function: &Function) -> Check {
    check_layout(function).map_err(|reason| format!(": {reason}"))?;
    for (index, instruction) in function.instructions.iter().enumerate() {
        check_instruction(program, function, index, *instruction)
            .map_err(|reason| format!(", instruction {index} {:?}: {reason}", instruction.op))?;
    }
    Ok(())
}

/// Checks everything in a function except its single instructions.
fn check_layout(function: &Function) -> Check {
    let locals = function.locals.len();
    ensure(
        usize::from(function.parameters) <= locals,
        "there are more parameters than locals",
    )?;
    ensure(
        locals <= usize::from(function.registers),
        "there are more locals than registers",
    )?;
    // Without this, the engine would run past the end of the function.
    ensure(
        function
            .instructions
            .last()
            .is_some_and(|last| matches!(last.op, Op::Return | Op::Jump)),
        "the last instruction is not Return or Jump",
    )?;
    check_lines(&function.lines, function.instructions.len())
}

fn check_lines(lines: &[LineEntry], instructions: usize) -> Check {
    ensure(
        lines.first().is_some_and(|first| first.start == 0),
        "the line table does not start at instruction 0",
    )?;
    ensure(
        lines.is_sorted_by_key(|entry| entry.start),
        "the line table is not sorted",
    )?;
    ensure(
        lines
            .iter()
            .all(|entry| is_index(entry.start, instructions)),
        "the line table goes past the last instruction",
    )
}

fn check_instruction(
    program: &Program,
    function: &Function,
    index: usize,
    instruction: Instruction,
) -> Check {
    let Instruction { op, a, b, c } = instruction;
    let value = instruction.value();
    let register =
        |register: u32| ensure_index("register", register, usize::from(function.registers));
    let jump = || check_jump(index, value, function.instructions.len());

    // Do not add a `_` arm. A new instruction needs its own decision here.
    match op {
        Op::LoadConst => {
            register(a.into())?;
            ensure_index("constant", value, program.constants.len())
        }
        Op::LoadInt | Op::Return => register(a.into()),
        Op::LoadSpecial => {
            register(a.into())?;
            ensure_index("special value", value, 3)
        }
        Op::Move | Op::Neg | Op::Not => {
            register(a.into())?;
            register(b.into())
        }
        Op::LoadGlobal | Op::StoreGlobal => {
            register(a.into())?;
            ensure_index("global", value, program.globals.len())
        }
        // Locals are registers too, so this also covers the register.
        Op::CheckLocal => ensure_index("local", a, function.locals.len()),
        Op::Add
        | Op::Sub
        | Op::Mul
        | Op::FloorDiv
        | Op::Mod
        | Op::Pow
        | Op::Eq
        | Op::Ne
        | Op::Lt
        | Op::Le
        | Op::Gt
        | Op::Ge => {
            register(a.into())?;
            register(b.into())?;
            register(c.into())
        }
        Op::Jump => jump(),
        Op::JumpIfFalse | Op::JumpIfTrue => {
            register(a.into())?;
            jump()
        }
        Op::MakeFunction => {
            register(a.into())?;
            ensure_index("function", value, program.functions.len())
        }
        Op::Call => {
            register(a.into())?;
            // The last argument is the highest register, or the called value if
            // there are no arguments. The sum may not fit in 16 bits.
            register(u32::from(b).saturating_add(c.into()))
        }
    }
}

/// Checks that `index + 1 + value` is an instruction.
fn check_jump(index: usize, value: i32, instructions: usize) -> Check {
    let target = i64::try_from(index)
        .ok()
        .and_then(|index| index.checked_add(1))
        .and_then(|next| next.checked_add(value.into()));
    ensure(
        target.is_some_and(|target| is_index(target, instructions)),
        "the jump leaves the function",
    )
}

fn ensure_index<T>(kind: &str, index: T, length: usize) -> Check
where
    T: Copy + std::fmt::Display + TryInto<usize>,
{
    if is_index(index, length) {
        Ok(())
    } else {
        Err(format!("{kind} {index} is out of range"))
    }
}

fn is_index(index: impl TryInto<usize>, length: usize) -> bool {
    index.try_into().is_ok_and(|index| index < length)
}

fn ensure(condition: bool, reason: &str) -> Check {
    if condition {
        Ok(())
    } else {
        Err(reason.to_owned())
    }
}
