//! Checks that a program is safe to run.
//!
//! The engine reads registers, tables and instructions without checking them
//! again. A rule that is missing here becomes invalid memory access there.

mod depth;
#[cfg(test)]
mod tests;

use crate::{Constant, Function, FunctionKind, Instruction, LineEntry, LoadError, Op, Program};

/// A program that follows every rule the engine relies on.
///
/// Only [`Program::verify`] and [`load`] create one.
///
/// The checks leave these things to the engine:
///
/// - A register can be read before anything sets it.
/// - A register can hold any value. So the engine must check that it is a cell, a
///   list, a function or the namespace of a class body if the instruction needs that.
/// - An operand that an instruction does not use can have any value. Do not
///   turn it into a register or an index. An optional operand is unused if its bit
///   is not set. [`Op::KeywordNames`] and operations added in format 3 require
///   zero for unused fields.
/// - The engine checks dynamic values, including unset inputs, exception slot
///   contents and the type of every element of a tuple of names. Read inputs
///   before writing any overlapping destination.
/// - A range without registers can start at `registers`. There is no register to
///   read at that position. This holds for the arguments of a call too.
/// - The arguments of a call are not compared with the parameters of the called
///   function, which is only known at run time. The same is true for the cells of
///   [`Op::SetClosure`] and the free names of the function.
/// - The names in [`Op::KeywordNames`] can repeat.
/// - The names in `locals` can repeat too, even those of parameters. So binding
///   arguments by name does not fill every parameter.
/// - A float constant can have any bits. Turn every NaN into one bit pattern before
///   it becomes a value.
/// - Constant tuples can be nested deeply and share entries, so 40 small constants
///   can describe 2^40 leaves. Build one object per constant, in order, and never
///   expand a tuple recursively.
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
        // The format is ahead of the interpreter. Never pass an unsupported
        // feature to either dispatch loop, even in unreachable code.
        for function in &self.functions {
            if let Some(ins) = function.instructions.iter().find(|ins| {
                matches!(
                    ins.op,
                    Op::Raise
                        | Op::PushNoExc
                        | Op::Reraise
                        | Op::PopExc
                        | Op::CheckExc
                        | Op::BindSpecial
                        | Op::ExcInfo
                        | Op::Yield
                        | Op::Delegate
                        | Op::Send
                        | Op::GetLen
                        | Op::MatchSequence
                        | Op::MatchMapping
                        | Op::MatchKeys
                        | Op::MatchClass
                        | Op::Import
                        | Op::ImportFrom
                )
            }) {
                return Err(LoadError::Invalid(format!("{:?} is not supported", ins.op)));
            }
            if function.kind != FunctionKind::Plain {
                return Err(LoadError::Invalid(
                    "resumable functions are not supported".into(),
                ));
            }
            if !function.handlers.is_empty() {
                return Err(LoadError::Invalid(
                    "exception handlers are not supported".into(),
                ));
            }
        }
        Ok(VerifiedProgram(self))
    }
}

/// The error says which rule is broken.
type Check = Result<(), String>;

fn check_program(program: &Program) -> Check {
    let module = program.functions.first().ok_or("there is no module body")?;
    ensure(
        module.kind == FunctionKind::Plain,
        "the module body cannot resume",
    )?;
    ensure(
        parameter_count(module) == 0,
        "the module body has parameters",
    )?;
    ensure(module.free.is_empty(), "the module body has free names")?;
    for (index, constant) in program.constants.iter().enumerate() {
        check_constant(index, constant).map_err(|reason| format!("constant {index} {reason}"))?;
    }
    let are_names: Vec<bool> = program
        .constants
        .iter()
        .map(|constant| is_tuple_of_strings(&program.constants, constant))
        .collect();
    for (index, function) in program.functions.iter().enumerate() {
        check_function(program, &are_names, function)
            .map_err(|reason| format!("function {index} {:?}{reason}", function.name))?;
    }
    Ok(())
}

fn check_constant(index: usize, constant: &Constant) -> Check {
    match constant {
        Constant::None
        | Constant::False
        | Constant::True
        | Constant::Ellipsis
        | Constant::Str(_)
        | Constant::Bytes(_)
        | Constant::Float(_) => Ok(()),
        Constant::Int(text) => {
            let digits = text.strip_prefix('-').unwrap_or(text);
            ensure(
                !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "is not an integer",
            )
        }
        Constant::Tuple(entries) => entries
            .iter()
            .find(|&&entry| !is_index(entry, index))
            .map_or(Ok(()), |entry| {
                Err(format!(
                    "contains constant {entry}, which does not come before it"
                ))
            }),
    }
}

fn is_tuple_of_strings(constants: &[Constant], constant: &Constant) -> bool {
    let is_string = |entry: &u32| {
        let entry = usize::try_from(*entry)
            .ok()
            .and_then(|at| constants.get(at));
        matches!(entry, Some(Constant::Str(_)))
    };
    matches!(constant, Constant::Tuple(entries) if entries.iter().all(is_string))
}

fn check_function(program: &Program, are_names: &[bool], function: &Function) -> Check {
    check_layout(program, function).map_err(|reason| format!(": {reason}"))?;
    let mut checker = InstructionChecker {
        program,
        are_names,
        function,
        used_sites: vec![false; function.sites.len()],
        check_depth: !function.handlers.is_empty(),
    };
    for (index, instruction) in function.instructions.iter().enumerate() {
        checker
            .check(index, *instruction)
            .map_err(|reason| format!(", instruction {index} {:?}: {reason}", instruction.op))?;
    }
    check_lines(&function.lines, &function.instructions).map_err(|reason| format!(": {reason}"))?;
    if checker.check_depth {
        depth::check(function).map_err(|reason| format!(": {reason}"))?;
    }
    Ok(())
}

/// The number of all parameters. The sum may not fit in 16 bits.
fn parameter_count(function: &Function) -> u32 {
    u32::from(function.positional)
        .saturating_add(function.keyword_only.into())
        .saturating_add(function.has_rest.into())
        .saturating_add(function.has_keywords.into())
}

/// Checks everything in a function except its single instructions.
fn check_layout(program: &Program, function: &Function) -> Check {
    let first_free = usize::from(function.first_free);
    ensure(
        function.positional_only <= function.positional,
        "there are more positional-only parameters than positional ones",
    )?;
    ensure(
        usize::try_from(parameter_count(function))
            .is_ok_and(|count| count <= function.locals.len()),
        "there are more parameters than locals",
    )?;
    ensure(
        function.locals.len() <= first_free,
        "there are more locals than registers before the free names",
    )?;
    ensure(
        first_free.saturating_add(function.free.len()) <= usize::from(function.registers),
        "there are more free names than registers",
    )?;
    for name in &function.sites {
        ensure_index("name", *name, program.names.len())?;
    }
    // Without this, the engine would run past the end of the function.
    ensure(
        function
            .instructions
            .last()
            .is_some_and(|last| matches!(last.op, Op::Return | Op::Jump)),
        "the last instruction is not Return or Jump",
    )?;
    ensure(
        function.kind == FunctionKind::Plain || !function.is_class_body(),
        "a class body cannot resume",
    )?;
    check_handlers(function)
}

fn check_lines(lines: &[LineEntry], instructions: &[Instruction]) -> Check {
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
            .all(|entry| is_index(entry.start, instructions.len())),
        "the line table goes past the last instruction",
    )?;
    ensure(
        lines
            .iter()
            .all(|entry| !is_metadata(instructions, entry.start)),
        "a line starts at KeywordNames",
    )
}

fn is_metadata(instructions: &[Instruction], index: u32) -> bool {
    usize::try_from(index)
        .ok()
        .and_then(|at| instructions.get(at))
        .is_some_and(|ins| ins.op == Op::KeywordNames)
}

fn check_handlers(function: &Function) -> Check {
    let instructions = &function.instructions;
    let mut previous_end = 0;
    for handler in &function.handlers {
        let range = handler.start..handler.end;
        ensure(!range.is_empty(), "empty handler range")?;
        ensure(
            range.start >= previous_end,
            "overlapping or unordered handler ranges",
        )?;
        ensure(
            usize::try_from(range.end).is_ok_and(|end| end <= instructions.len()),
            "handler range leaves the function",
        )?;
        ensure(
            !is_metadata(instructions, range.start) && !is_metadata(instructions, range.end),
            "handler boundary splits a keyword call",
        )?;
        ensure(
            !range.contains(&handler.target),
            "handler targets its own range",
        )?;
        ensure_index("handler target", handler.target, instructions.len())?;
        let target = usize::try_from(handler.target).map_err(|_| "invalid handler target")?;
        ensure(
            !inside_send(instructions, target),
            "handler targets the middle of Send",
        )?;
        ensure(
            !is_metadata(instructions, handler.target),
            "handler targets KeywordNames",
        )?;
        ensure_index("exception register", handler.exc, function.registers.into())?;
        ensure(
            usize::from(handler.keep) < instructions.len(),
            "handler depth exceeds instruction count",
        )?;
        previous_end = range.end;
    }
    Ok(())
}

/// Only Send itself may be entered from outside its four-instruction loop.
fn inside_send(instructions: &[Instruction], target: usize) -> bool {
    instructions
        .get(target.saturating_sub(3)..target)
        .is_some_and(|before| before.iter().any(|ins| ins.op == Op::Send))
}

fn jump_target(index: usize, value: i32) -> Result<usize, String> {
    index
        .checked_add(1)
        .and_then(|next| next.checked_add_signed(isize::try_from(value).ok()?))
        .ok_or_else(|| "the jump leaves the function".to_owned())
}

/// Checks the instructions of one function.
struct InstructionChecker<'program> {
    program: &'program Program,
    /// For each constant, if it is a tuple of strings. Many calls can share one long
    /// tuple, so they must not walk it again.
    are_names: &'program [bool],
    function: &'program Function,
    /// For each site, if an earlier instruction uses it.
    used_sites: Vec<bool>,
    check_depth: bool,
}

impl InstructionChecker<'_> {
    #[allow(
        clippy::too_many_lines,
        reason = "one list shows that every instruction has its check"
    )]
    fn check(&mut self, index: usize, instruction: Instruction) -> Check {
        let Instruction { op, a, b, c } = instruction;
        let value = instruction.value();

        // Do not add a `_` arm. A new instruction needs its own decision here.
        match op {
            Op::LoadConst => {
                self.registers([a])?;
                ensure_index("constant", value, self.program.constants.len())
            }
            Op::LoadInt | Op::Return | Op::DeleteCell => self.registers([a]),
            Op::LoadSpecial => {
                self.registers([a])?;
                ensure_index("special value", value, 5)
            }
            Op::Move
            | Op::Neg
            | Op::Not
            | Op::LoadCell
            | Op::StoreCell
            | Op::Pos
            | Op::Invert
            | Op::GetIter
            | Op::ListAppend
            | Op::SetAdd
            | Op::ListExtend
            | Op::SetUpdate
            | Op::DictUpdate
            | Op::KeywordsUpdate
            | Op::ListToTuple
            | Op::DeleteItem
            | Op::SetDefaults
            | Op::SetKeywordDefaults
            | Op::SetAnnotations => self.registers([a, b]),
            Op::LoadGlobal | Op::StoreGlobal => {
                self.registers([a])?;
                ensure_index("global", value, self.program.globals.len())
            }
            Op::DeleteGlobal => ensure_index("global", value, self.program.globals.len()),
            // Locals are registers too, so this also covers the register.
            Op::CheckLocal | Op::DeleteLocal => {
                ensure_index("local", a, self.function.locals.len())
            }
            Op::Add
            | Op::Sub
            | Op::Mul
            | Op::FloorDiv
            | Op::Mod
            | Op::Pow
            | Op::TrueDiv
            | Op::MatMul
            | Op::LShift
            | Op::RShift
            | Op::And
            | Op::Or
            | Op::Xor
            | Op::InPlaceAdd
            | Op::InPlaceSub
            | Op::InPlaceMul
            | Op::InPlaceFloorDiv
            | Op::InPlaceMod
            | Op::InPlacePow
            | Op::InPlaceTrueDiv
            | Op::InPlaceMatMul
            | Op::InPlaceLShift
            | Op::InPlaceRShift
            | Op::InPlaceAnd
            | Op::InPlaceOr
            | Op::InPlaceXor
            | Op::Eq
            | Op::Ne
            | Op::Lt
            | Op::Le
            | Op::Gt
            | Op::Ge
            | Op::Is
            | Op::IsNot
            | Op::In
            | Op::NotIn
            | Op::DictSet
            | Op::GetItem
            | Op::SetItem
            | Op::CheckExc
            | Op::MatchKeys
            | Op::ImportFrom => self.registers([a, b, c]),
            Op::Jump => self.jump(index, value),
            Op::JumpIfFalse | Op::JumpIfTrue | Op::JumpIfSet => {
                self.registers([a])?;
                self.jump(index, value)
            }
            Op::MakeFunction => {
                self.registers([a])?;
                ensure_index("function", value, self.program.functions.len())
            }
            Op::MakeCell => {
                self.registers([a])?;
                ensure_flag(b)
            }
            Op::ForIter => {
                self.registers([a, b])?;
                self.jump_follows(index)
            }
            Op::Unpack => {
                self.registers([b])?;
                self.range(a, c.into())
            }
            Op::UnpackRest => {
                self.registers([b])?;
                let [before, after] = c.to_be_bytes();
                let others = u32::from(before).saturating_add(after.into());
                self.range(a, others.saturating_add(1))
            }
            Op::BuildList | Op::BuildTuple | Op::BuildSet | Op::BuildString | Op::SetClosure => {
                self.registers([a])?;
                self.range(b, c.into())
            }
            Op::BuildDict => {
                self.registers([a])?;
                self.range(b, u32::from(c).saturating_mul(2))
            }
            Op::FormatValue => {
                self.registers([a])?;
                ensure_index("format option", c, 8)?;
                let has_specification = c & 0b100 != 0;
                self.register_after(b, has_specification.into())
            }
            Op::BuildSlice | Op::MatchClass => {
                self.registers([a])?;
                self.register_after(b, 2)
            }
            Op::GetAttr | Op::SetAttr => {
                self.registers([a, b])?;
                self.site(c)
            }
            Op::DeleteAttr | Op::Import => {
                self.registers([a])?;
                self.name(value)
            }
            Op::LoadMethod => {
                self.registers([b])?;
                self.register_after(a, 1)?;
                self.site(c)
            }
            // The last argument is the highest register, or the called value if
            // there are no arguments.
            Op::Call => {
                self.registers([a])?;
                self.register_after(b, c.into())
            }
            // As for `Call`, but the first argument of a method comes before the
            // others, in a register of its own.
            Op::CallMethod => {
                self.registers([a])?;
                self.register_after(b, u32::from(c).saturating_add(1))
            }
            Op::CallKeywords => {
                self.registers([a])?;
                self.register_after(b, c.into())?;
                ensure(
                    self.op_after(index, 1) == Some(Op::KeywordNames),
                    "KeywordNames does not follow",
                )
            }
            Op::KeywordNames => self.keyword_names(index, instruction),
            Op::CallSpread => {
                self.registers([a])?;
                ensure_flag(c)?;
                self.register_after(b, u32::from(c).saturating_add(1))
            }
            Op::MakeClass => {
                self.registers([a])?;
                ensure_flag(c)?;
                self.register_after(b, u32::from(c).saturating_add(2))
            }
            Op::LoadNamespace | Op::StoreNamespace => {
                self.registers([a])?;
                self.namespace_name(value)
            }
            Op::DeleteNamespace => self.namespace_name(value),
            Op::RaiseAssertion => {
                ensure_flag(b)?;
                if b == 0 { Ok(()) } else { self.registers([a]) }
            }
            Op::Raise => {
                ensure(c == 0, "unused raise operand")?;
                match b {
                    0 => ensure(a == 0, "unused bare raise operand"),
                    1 => self.registers([a]),
                    2 => self.register_after(a, 1),
                    _ => Err("invalid raise mode".into()),
                }
            }
            Op::PushNoExc | Op::Reraise | Op::PopExc => {
                self.check_depth = true;
                ensure(a == 0 && b == 0 && c == 0, "unused exception operands")
            }
            Op::BindSpecial => {
                self.registers([a, b])?;
                ensure_index("context manager method", c, 4)
            }
            Op::ExcInfo => {
                self.registers([b])?;
                self.register_after(a, 2)?;
                ensure(c == 0, "unused ExcInfo operand")
            }
            Op::Yield => {
                self.registers([a, b])?;
                ensure(c == 0, "unused Yield operand")?;
                let delegated = index
                    .checked_sub(2)
                    .and_then(|at| self.function.instructions.get(at))
                    .is_some_and(|ins| ins.op == Op::Send);
                ensure(
                    self.function.kind == FunctionKind::Generator
                        || (self.function.kind == FunctionKind::Coroutine && delegated),
                    "invalid yield in this function",
                )?;
                ensure(
                    !matches!(self.op_after(index, 1), None | Some(Op::KeywordNames)),
                    "invalid yield continuation",
                )
            }
            Op::Delegate => {
                self.registers([a, b])?;
                ensure(
                    matches!(
                        (self.function.kind, c),
                        (FunctionKind::Generator, 0) | (FunctionKind::Coroutine, 1)
                    ),
                    "invalid delegation mode for this function",
                )
            }
            Op::Send => self.send(index, a, b, c),
            Op::GetLen | Op::MatchSequence | Op::MatchMapping => {
                self.registers([a, b])?;
                ensure(c == 0, "unused pattern operand")
            }
        }
    }

    fn registers<const N: usize>(&self, registers: [u16; N]) -> Check {
        registers
            .into_iter()
            .try_for_each(|register| self.register_after(register, 0))
    }

    /// Checks the register `first + distance`. The sum may not fit in 16 bits.
    fn register_after(&self, first: u16, distance: u32) -> Check {
        let register = u32::from(first).saturating_add(distance);
        ensure_index("register", register, self.function.registers.into())
    }

    /// Checks `count` registers from `first` on. Without any, `first` can be the
    /// position after the last register, but not a later one.
    fn range(&self, first: u16, count: u32) -> Check {
        let end = u32::from(first).saturating_add(count);
        if end <= self.function.registers.into() {
            Ok(())
        } else {
            Err(format!("the registers up to {end} are out of range"))
        }
    }

    fn name(&self, index: i32) -> Check {
        ensure_index("name", index, self.program.names.len())
    }

    /// Checks a name that belongs to the namespace of a class body.
    fn namespace_name(&self, index: i32) -> Check {
        ensure(
            self.function.kind == FunctionKind::Plain,
            "a class body cannot resume",
        )?;
        // The namespace is the only argument, so it is in register 0.
        ensure(
            self.function.positional == 1 && parameter_count(self.function) == 1,
            "the function is not a class body",
        )?;
        self.name(index)
    }

    /// Checks a site and marks it as used.
    fn site(&mut self, site: u16) -> Check {
        ensure_index("site", site, self.used_sites.len())?;
        if let Some(is_used) = self.used_sites.get_mut(usize::from(site)) {
            // A cache is only right for the instruction that filled it.
            if *is_used {
                return Err(format!("another instruction uses site {site}"));
            }
            *is_used = true;
        }
        Ok(())
    }

    fn op_after(&self, index: usize, distance: usize) -> Option<Op> {
        let instruction = self.function.instructions.get(index.checked_add(distance)?);
        instruction.map(|instruction| instruction.op)
    }

    /// Checks that the engine can run the next instruction or skip it.
    fn jump_follows(&self, index: usize) -> Check {
        ensure(
            self.op_after(index, 1) == Some(Op::Jump),
            "Jump does not follow",
        )?;
        ensure(
            self.op_after(index, 2).is_some(),
            "nothing follows the Jump",
        )
    }

    /// Checks that `index + 1 + value` is an instruction that can run on its own.
    fn jump(&self, index: usize, value: i32) -> Check {
        let instructions = &self.function.instructions;
        let target = jump_target(index, value)?;
        let ins = instructions
            .get(target)
            .ok_or("the jump leaves the function")?;
        ensure(ins.op != Op::KeywordNames, "the jump goes to KeywordNames")?;
        ensure(
            !inside_send(instructions, target),
            "jump into the middle of Send",
        )
    }

    fn send(&self, index: usize, a: u16, b: u16, c: u16) -> Check {
        self.registers([a, b, c])?;
        ensure(
            self.function.kind != FunctionKind::Plain,
            "Send in a plain function",
        )?;
        ensure(a != b && b != c && a != c, "Send needs distinct registers")?;
        let Some([_, done, suspend, back, ..]) = self.function.instructions.get(index..) else {
            return Err("incomplete Send loop".into());
        };
        // Both jumps also go through the ordinary jump target check.
        ensure(
            done.op == Op::Jump
                && *suspend == Instruction::abc(Op::Yield, a, c, 0)
                && back.op == Op::Jump
                && back.value() == -4,
            "invalid Send loop",
        )
    }

    fn keyword_names(&self, index: usize, instruction: Instruction) -> Check {
        let call = index
            .checked_sub(1)
            .and_then(|before| self.function.instructions.get(before))
            .filter(|before| before.op == Op::CallKeywords)
            .ok_or("there is no CallKeywords before it")?;
        ensure(instruction.a == 0, "operand a is not 0")?;

        let constants = &self.program.constants;
        let value = instruction.value();
        ensure_index("constant", value, constants.len())?;
        let index = usize::try_from(value).ok();
        let are_names = index.and_then(|index| self.are_names.get(index));
        let names = match index.and_then(|index| constants.get(index)) {
            Some(Constant::Tuple(names)) if are_names == Some(&true) => names,
            _ => return Err(format!("constant {value} is not a tuple of strings")),
        };
        ensure(
            names.len() <= usize::from(call.c),
            "there are more keyword names than arguments",
        )
    }
}

fn ensure_flag(flag: u16) -> Check {
    ensure_index("flag", flag, 2)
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
