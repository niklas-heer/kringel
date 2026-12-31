//! Turns the syntax tree into a program.
//!
//! The first registers of a function hold its locals. The registers after them
//! are a stack of temporary values.

mod expressions;
mod functions;
mod statements;

use std::collections::{HashMap, HashSet};

use kringel_bytecode::{
    Constant, Function, Instruction, LineEntry, Op, Program, is_missing_built_in,
};
use ruff_python_ast::Stmt;
use ruff_text_size::{Ranged, TextSize};

use crate::literals::NONE;
use crate::scope::check_module;
use crate::{CompileError, Source};
use statements::Loop;

pub fn lower(source: &Source<'_>, body: &[Stmt]) -> Result<Program, CompileError> {
    check_module(source, body)?;
    let mut module = Module {
        source,
        globals: Table::default(),
        stored_globals: HashSet::new(),
        missing_built_ins: Vec::new(),
        constant_indexes: HashMap::new(),
        constants: Vec::new(),
        functions: Vec::new(),
    };
    let start = TextSize::new(0);
    let main = Lowering::new(&mut module, None).finish("<module>", 0, body, start)?;
    module.check_built_ins()?;
    let mut functions = vec![main];
    functions.append(&mut module.functions);
    Ok(Program {
        file_name: source.file_name.to_owned(),
        globals: module.globals.names,
        names: Vec::new(),
        constants: module.constants,
        functions,
    })
}

type Lowered = Result<(), CompileError>;

/// Names and their indexes.
#[derive(Default)]
struct Table {
    names: Vec<String>,
    indexes: HashMap<String, usize>,
}

impl Table {
    fn index(&mut self, name: &str) -> usize {
        if let Some(&index) = self.indexes.get(name) {
            return index;
        }
        let index = self.names.len();
        self.names.push(name.to_owned());
        self.indexes.insert(name.to_owned(), index);
        index
    }
}

/// What the functions of a program share.
struct Module<'source> {
    source: &'source Source<'source>,
    globals: Table,
    stored_globals: HashSet<String>,
    /// Built-in names that the program reads and Kringel does not have.
    missing_built_ins: Vec<(String, TextSize)>,
    constant_indexes: HashMap<Constant, usize>,
    constants: Vec<Constant>,
    /// Without the module body, which becomes the first function.
    functions: Vec<Function>,
}

impl Module<'_> {
    fn constant(&mut self, constant: Constant) -> usize {
        if let Some(&index) = self.constant_indexes.get(&constant) {
            return index;
        }
        let index = self.constants.len();
        self.constant_indexes.insert(constant.clone(), index);
        self.constants.push(constant);
        index
    }

    /// Without this check, the program would fail with a misleading `NameError`.
    fn check_built_ins(&self) -> Lowered {
        self.missing_built_ins
            .iter()
            .find(|(name, _)| !self.stored_globals.contains(name))
            .map_or(Ok(()), |(name, position)| {
                Err(self
                    .source
                    .unsupported(*position, &format!("the built-in name '{name}'")))
            })
    }
}

/// A place in the instructions that jumps can go to.
#[derive(Default)]
struct Label {
    position: Option<usize>,
    /// Jumps that wait for the position.
    jumps: Vec<usize>,
    /// The state after these jumps.
    state: State,
}

/// For each local, if it certainly has a value here. `None` means that the
/// program never gets here.
type State = Option<Vec<bool>>;

/// Combines the states of two ways to the same place.
fn join(left: State, right: State) -> State {
    match (left, right) {
        (Some(left), Some(right)) => Some(
            left.into_iter()
                .zip(right)
                .map(|(left, right)| left && right)
                .collect(),
        ),
        (left, right) => left.or(right),
    }
}

/// Creates the instructions of one function.
struct Lowering<'module, 'source> {
    module: &'module mut Module<'source>,
    /// The registers of the locals. The module body has none.
    locals: Option<HashMap<String, u16>>,
    instructions: Vec<Instruction>,
    lines: Vec<LineEntry>,
    /// The first register that is not in use.
    next_register: usize,
    /// How many registers the function needs.
    registers: usize,
    /// The state after the last instruction.
    state: State,
    /// The innermost loop comes last.
    loops: Vec<Loop>,
}

impl<'module, 'source> Lowering<'module, 'source> {
    fn new(module: &'module mut Module<'source>, locals: Option<HashMap<String, u16>>) -> Self {
        let count = locals.as_ref().map_or(0, HashMap::len);
        Self {
            module,
            locals,
            instructions: Vec::new(),
            lines: Vec::new(),
            next_register: count,
            registers: count,
            state: Some(vec![false; count]),
            loops: Vec::new(),
        }
    }

    /// Compiles the body and returns the function without the names of its locals.
    fn finish(
        mut self,
        name: &str,
        parameters: u16,
        body: &[Stmt],
        start: TextSize,
    ) -> Result<Function, CompileError> {
        if let Some(state) = &mut self.state {
            state
                .iter_mut()
                .take(parameters.into())
                .for_each(|is_set| *is_set = true);
        }
        self.statements(body)?;
        if self.state.is_some() {
            let end = body.last().map_or(start, Ranged::start);
            let none = self.push_register(end)?;
            self.emit(end, Instruction::wide(Op::LoadSpecial, none, NONE))?;
            self.emit(end, Instruction::abc(Op::Return, none, 0, 0))?;
        }
        let locals = self.locals.as_ref().map_or(0, HashMap::len);
        let first_free = self.register(locals, start)?;
        Ok(Function {
            name: name.to_owned(),
            qualified_name: name.to_owned(),
            doc: None,
            positional_only: 0,
            positional: parameters,
            keyword_only: 0,
            has_rest: false,
            has_keywords: false,
            registers: self.register(self.registers, start)?,
            locals: Vec::new(),
            first_free,
            free: Vec::new(),
            sites: Vec::new(),
            instructions: self.instructions,
            lines: self.lines,
        })
    }

    fn unsupported(&self, node: &impl Ranged, feature: &str) -> CompileError {
        self.module.source.unsupported(node.start(), feature)
    }

    fn syntax(&self, node: &impl Ranged, message: &str) -> CompileError {
        self.module.source.syntax(node.start(), message)
    }
}

/// Registers, instructions and jumps.
impl Lowering<'_, '_> {
    fn register(&self, register: usize, position: TextSize) -> Result<u16, CompileError> {
        u16::try_from(register).map_err(|_| {
            self.module
                .source
                .unsupported(position, "a function that needs more than 65,535 registers")
        })
    }

    /// Takes the next register.
    fn push_register(&mut self, position: TextSize) -> Result<u16, CompileError> {
        let register = self.register(self.next_register, position)?;
        self.next_register = self.next_register.saturating_add(1);
        self.registers = self.registers.max(self.next_register);
        // The number of registers must fit into 16 bits too.
        self.register(self.registers, position)?;
        Ok(register)
    }

    /// Converts an index or a distance to an operand.
    fn operand_value(
        &self,
        value: impl TryInto<i32>,
        position: TextSize,
    ) -> Result<i32, CompileError> {
        value.try_into().map_err(|_| {
            self.module
                .source
                .unsupported(position, "a program with more than 2,147,483,647 parts")
        })
    }

    /// Adds an instruction, unless the program never gets here.
    ///
    /// The position is where the expression or statement starts. `CPython` reports
    /// that line too.
    fn emit(&mut self, position: TextSize, instruction: Instruction) -> Lowered {
        if self.state.is_none() {
            return Ok(());
        }
        let line = self.module.source.line(position);
        if self.lines.last().is_none_or(|last| last.line != line) {
            let start = self.operand_value(self.instructions.len(), position)?;
            self.lines.push(LineEntry {
                start: start.unsigned_abs(),
                line,
            });
        }
        self.instructions.push(instruction);
        Ok(())
    }

    /// Adds an instruction with an index as its operand.
    fn emit_index(&mut self, position: TextSize, op: Op, register: u16, index: usize) -> Lowered {
        let index = self.operand_value(index, position)?;
        self.emit(position, Instruction::wide(op, register, index))
    }

    /// Adds a jump. The register is only used by conditional jumps.
    fn jump(&mut self, position: TextSize, op: Op, register: u16, label: &mut Label) -> Lowered {
        if self.state.is_none() {
            return Ok(());
        }
        let jump = self.instructions.len();
        self.emit(position, Instruction::wide(op, register, 0))?;
        if let Some(target) = label.position {
            // Locals never lose their value, so the state at the start of a loop
            // also holds for later rounds. `del` will change that.
            self.set_target(position, jump, target)?;
        } else {
            label.jumps.push(jump);
            label.state = join(label.state.take(), self.state.clone());
        }
        if op == Op::Jump {
            self.state = None;
        }
        Ok(())
    }

    /// Puts a label after the last instruction.
    fn bind(&mut self, position: TextSize, label: &mut Label) -> Lowered {
        let target = self.instructions.len();
        label.position = Some(target);
        for jump in std::mem::take(&mut label.jumps) {
            self.set_target(position, jump, target)?;
        }
        self.state = join(self.state.take(), label.state.take());
        Ok(())
    }

    fn set_target(&mut self, position: TextSize, jump: usize, target: usize) -> Lowered {
        let target = self.operand_value(target, position)?;
        let next = self.operand_value(jump.saturating_add(1), position)?;
        // Neither is negative, so the difference fits.
        let distance = target.saturating_sub(next);
        if let Some(instruction) = self.instructions.get_mut(jump) {
            *instruction = Instruction::wide(instruction.op, instruction.a, distance);
        }
        Ok(())
    }
}

/// Names.
impl Lowering<'_, '_> {
    /// Returns the register of a local.
    fn local(&self, name: &str) -> Option<u16> {
        self.locals.as_ref()?.get(name).copied()
    }

    /// Returns the register of a local, or a new one with the value of a global.
    fn read_name(&mut self, position: TextSize, name: &str) -> Result<u16, CompileError> {
        let Some(local) = self.local(name) else {
            let register = self.push_register(position)?;
            self.load_global(position, name, register)?;
            return Ok(register);
        };
        let is_set = self
            .state
            .as_ref()
            .and_then(|state| state.get(usize::from(local)));
        if is_set == Some(&false) {
            self.emit(position, Instruction::abc(Op::CheckLocal, local, 0, 0))?;
            // The program only continues if the local has a value.
            self.set_assigned(local);
        }
        Ok(local)
    }

    fn copy_name(&mut self, position: TextSize, name: &str, target: u16) -> Lowered {
        if self.local(name).is_none() {
            return self.load_global(position, name, target);
        }
        let local = self.read_name(position, name)?;
        if local == target {
            return Ok(());
        }
        self.emit(position, Instruction::abc(Op::Move, target, local, 0))
    }

    fn load_global(&mut self, position: TextSize, name: &str, target: u16) -> Lowered {
        if is_missing_built_in(name) {
            let missing = &mut self.module.missing_built_ins;
            missing.push((name.to_owned(), position));
        }
        let index = self.module.globals.index(name);
        self.emit_index(position, Op::LoadGlobal, target, index)
    }

    fn store_global(&mut self, position: TextSize, name: &str, value: u16) -> Lowered {
        self.module.stored_globals.insert(name.to_owned());
        let index = self.module.globals.index(name);
        self.emit_index(position, Op::StoreGlobal, value, index)
    }

    fn set_assigned(&mut self, local: u16) {
        let state = self.state.as_mut();
        if let Some(is_set) = state.and_then(|state| state.get_mut(usize::from(local))) {
            *is_set = true;
        }
    }
}
