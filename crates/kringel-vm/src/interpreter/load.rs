//! Loading programs into the tables of the engine.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "a file and the tables of the engine are far smaller than usize"
)]

use std::sync::Arc;

use kringel_bytecode::{
    Constant, Function, FunctionKind, Instruction, Op, Program, ProgramIdentity, VerifiedProgram,
};

use super::{Code, Interpreter, Site, SuperMethod};
use crate::error::{ErrorKind, Limit, Raised};
use crate::heap::{Bytes, Dict, Module};
use crate::int::parse_int;
use crate::memory::Memory;
use crate::types::shape::Symbol;
use crate::types::{dict, module::Binding};
use crate::value::Value;
use crate::vm::Vm;

/// Only the linker can turn program indexes into engine indexes.
#[derive(Clone, Copy)]
#[repr(transparent)]
pub(super) struct LinkedInstruction(Instruction);

impl LinkedInstruction {
    pub(super) const fn instruction(self) -> Instruction {
        self.0
    }
}

const _: () = {
    assert!(size_of::<LinkedInstruction>() == 8);
    assert!(align_of::<LinkedInstruction>() == align_of::<Instruction>());
};

/// The position of a function in the engine.
///
/// The linker assigns one to each function. Tracebacks retain it after the frame is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeId(pub(super) u32);

#[cfg(test)]
impl CodeId {
    /// Nothing may call a function with this code.
    pub const fn for_tests() -> Self {
        Self(u32::MAX)
    }
}

impl Interpreter {
    pub(super) fn code(&self, id: CodeId) -> Option<&Code> {
        self.codes.get(usize::try_from(id.0).ok()?).map(Box::as_ref)
    }

    pub fn name(&self, id: CodeId) -> &str {
        self.code(id).map_or("", |code| &code.name)
    }

    /// The registry keeps the defining module alive, including for suspended frames.
    pub(crate) fn defining_module(&self, id: CodeId) -> Value {
        self.code(id).map_or(Value::UNSET, |code| code.module)
    }

    /// The docstring, or `None`.
    pub fn doc(&self, id: CodeId) -> Value {
        self.code(id).map_or(Value::NONE, |code| code.doc)
    }

    /// The name with the classes and functions around it, such as `C.f`.
    pub fn qualified_name(&self, id: CodeId) -> &str {
        self.code(id).map_or("", |code| &code.qualified_name)
    }

    /// Returns the position of a name in `globals`.
    fn global_slot(&mut self, name: Symbol) -> Result<usize, Raised> {
        if let Some(slot) = self.built_ins.position(name) {
            return Ok(slot);
        }
        self.add_global(name, Value::UNSET)
    }

    fn add_global(&mut self, name: Symbol, built_in: Value) -> Result<usize, Raised> {
        // Neither push may fail after the name has acquired a slot.
        self.memory.reserve(&mut self.globals, 1)?;
        self.memory.reserve(&mut self.is_own, 1)?;
        self.built_ins.set(name, built_in)?;
        self.is_own.push(false);
        self.globals.push(built_in);
        Ok(self.globals.len() - 1)
    }

    /// Sets the value that a global has while the program does not assign it.
    pub fn set_built_in(&mut self, name: Symbol, value: Value) -> Result<(), Raised> {
        let slot = self.global_slot(name)?;
        self.built_ins.set(name, value)?;
        if self.is_own.get(slot) == Some(&false)
            && let Some(global) = self.globals.get_mut(slot)
        {
            *global = value;
        }
        Ok(())
    }

    pub(crate) fn set_main_name(&mut self, name: Symbol, value: Value) -> Result<(), Raised> {
        self.main_name_slot = self.global_slot(name)?;
        self.main_name = value;
        self.assign_global(self.main_name_slot, value);
        Ok(())
    }

    /// Assigns a global like a program does.
    pub fn set_global(&mut self, name: Symbol, value: Value) -> Result<(), Raised> {
        let slot = self.global_slot(name)?;
        self.assign_global(slot, value);
        Ok(())
    }

    fn assign_global(&mut self, slot: usize, value: Value) {
        if let (Some(global), Some(is_own)) =
            (self.globals.get_mut(slot), self.is_own.get_mut(slot))
        {
            *global = value;
            *is_own = true;
        }
    }

    pub fn global(&self, name: Symbol) -> Value {
        let slot = self.built_ins.position(name);
        slot.and_then(|slot| self.globals.get(slot))
            .copied()
            .unwrap_or(Value::UNSET)
    }
}

/// Refusing a new program must not interrupt suspended generators or run cleanup.
#[derive(Debug)]
pub(super) enum StartError {
    Limit(Limit),
    Raised(Raised),
}

impl From<Raised> for StartError {
    fn from(error: Raised) -> Self {
        Self::Raised(error)
    }
}

pub(super) struct LinkedProgram {
    identity: ProgramIdentity,
    pub(super) module: Value,
    body: usize,
    doc_slot: usize,
}

impl Vm {
    pub(super) fn load(
        &mut self,
        module: Value,
        program: &VerifiedProgram,
    ) -> Result<usize, StartError> {
        self.load_into(module, program, false)
    }

    pub(super) fn load_into(
        &mut self,
        module: Value,
        program: &VerifiedProgram,
        dynamic: bool,
    ) -> Result<usize, StartError> {
        let identity = program.identity();
        let interpreter = &self.interpreter;
        if let Some(link) = interpreter
            .programs
            .iter()
            .rev()
            .find(|link| link.identity == identity && link.module == module)
        {
            let body = link.body;
            if dynamic {
                return Ok(body);
            }
            let doc = interpreter
                .codes
                .get(body)
                .map_or(Value::NONE, |code| code.doc);
            if module == Value::UNSET {
                self.interpreter.assign_global(link.doc_slot, doc);
            } else {
                let namespace = self.object::<Module>(module)?.namespace;
                let name = self.intern("__doc__")?;
                dict::insert(self, namespace, self.symbol_value(name)?, doc)?;
            }
            return Ok(body);
        }
        if interpreter.programs.len() >= interpreter.program_limit {
            return Err(StartError::Limit(Limit::Programs));
        }

        let binding = if dynamic || module == Value::UNSET {
            None
        } else {
            let namespace = self.object::<Module>(module)?.namespace;
            let name = self.intern("__doc__")?;
            let binding = Binding::lookup(self, namespace, self.symbol_value(name)?)?;
            // Comparing a key can run Python and link another program.
            if self.interpreter.programs.len() >= self.interpreter.program_limit {
                return Err(StartError::Limit(Limit::Programs));
            }
            Some(binding)
        };
        let interpreter = &self.interpreter;
        // No Python can observe these tails before publication. Staged constants
        // are already roots, including the strings used by function docstrings.
        let first_global = interpreter.globals.len();
        let first_constant = interpreter.constants.len();
        let first_code = interpreter.codes.len();
        let doc_slot = self
            .link_program(program, module, binding, dynamic)
            .inspect_err(|_| {
                let interpreter = &mut self.interpreter;
                interpreter.codes.truncate(first_code);
                interpreter.constants.truncate(first_constant);
                for slot in (first_global..interpreter.globals.len()).rev() {
                    if let Some((name, _)) = interpreter.built_ins.entry(slot) {
                        interpreter.built_ins.remove(name);
                    }
                }
                interpreter.globals.truncate(first_global);
                interpreter.is_own.truncate(first_global);
            })?;
        self.interpreter.programs.push(LinkedProgram {
            identity,
            module,
            body: first_code,
            doc_slot,
        });
        Ok(first_code)
    }

    fn link_program(
        &mut self,
        verified: &VerifiedProgram,
        module: Value,
        binding: Option<Binding>,
        dynamic: bool,
    ) -> Result<usize, Raised> {
        let interpreter = &mut self.interpreter;
        let program = verified.program();
        let functions = program.functions.len();
        let constants = program
            .constants
            .len()
            .checked_add(functions)
            .ok_or_else(too_many_programs)?;
        check_range(interpreter.codes.len(), functions)?;
        check_range(interpreter.constants.len(), constants)?;
        interpreter.memory.reserve(&mut interpreter.programs, 1)?;
        interpreter
            .memory
            .reserve(&mut interpreter.codes, functions)?;
        interpreter
            .memory
            .reserve(&mut interpreter.constants, constants)?;

        let mut globals = Vec::new();
        globals
            .try_reserve_exact(program.globals.len())
            .map_err(|_| Raised::memory_error())?;
        for text in &program.globals {
            let name = self.intern(text)?;
            // Most programs never name an exception. Allocate its class object
            // only when linking the first reference, including a shadowed name.
            if text.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
                && self.interpreter.built_ins.position(name).is_none()
                && let Some(kind) = ErrorKind::ALL.iter().find(|kind| kind.class_name() == text)
            {
                self.interpreter
                    .set_built_in(name, self.try_type_value(kind.type_id())?)?;
            }
            if matches!(text.as_str(), "eval" | "exec" | "compile") {
                self.dynamic_builtin(text)?;
            }
            globals.push(if module == Value::UNSET {
                self.interpreter.global_slot(name)?
            } else {
                usize::try_from(name.0).map_err(|_| too_many_programs())?
            });
        }
        let doc_name = self.intern("__doc__")?;
        let doc_slot = self.interpreter.global_slot(doc_name)?;
        let mut names = Vec::new();
        names
            .try_reserve_exact(program.names.len())
            .map_err(|_| Raised::memory_error())?;
        for name in &program.names {
            names.push(self.intern(name)?);
        }
        let tables = Tables {
            module,
            first_constant: self.interpreter.constants.len(),
            first_code: self.interpreter.codes.len(),
            globals,
            names,
        };
        for constant in &program.constants {
            let value = self.load_constant(constant, tables.first_constant)?;
            self.interpreter.constants.push(value);
        }
        let mut pending = self.interpreter.memory.staging();
        self.charge_link(&mut pending, verified, dynamic)?;
        let file: Arc<str> = program.file_name.as_str().into();
        for function in &program.functions {
            let code = self.load_function(function, &tables, &file, &mut pending)?;
            debug_assert!(code.handlers.is_sorted_by_key(|handler| handler.start));
            pending.charge(size_of::<Code>())?;
            self.interpreter.codes.push(Box::new(code));
        }
        let doc = self
            .interpreter
            .codes
            .get(tables.first_code)
            .ok_or_else(too_many_programs)?
            .doc;
        let staged = self.interpreter.memory.commit(pending)?;
        // The docstring is the last fallible change. Roll back the staged
        // charge along with the unpublished code if the dictionary cannot grow.
        if let Some(binding) = binding {
            binding
                .store(self, doc)
                .inspect_err(|_| self.interpreter.memory.release(staged))?;
        } else if !dynamic {
            self.interpreter.assign_global(doc_slot, doc);
        }
        Ok(doc_slot)
    }

    fn charge_link(
        &self,
        pending: &mut Memory,
        verified: &VerifiedProgram,
        dynamic: bool,
    ) -> Result<(), Raised> {
        let program = verified.program();
        // All module links share the same weak allocation. The host can
        // drop the original tables, but the allocation and counters stay.
        let counters = size_of::<[usize; 2]>();
        if !dynamic && pending.account().is_some() {
            let identity = verified.identity();
            if !self
                .interpreter
                .programs
                .iter()
                .any(|link| link.identity == identity)
            {
                pending.charge(counters + size_of::<Program>())?;
            }
        }
        // Each link shares one Arc<str> across all its functions.
        pending.charge(
            counters
                + program
                    .file_name
                    .len()
                    .next_multiple_of(align_of::<usize>()),
        )?;
        Ok(())
    }

    /// Creates the value of a constant. The earlier constants of the program are already
    /// in the table, from `first` on.
    fn load_constant(&self, constant: &Constant, first: usize) -> Result<Value, Raised> {
        Ok(match constant {
            Constant::None => Value::NONE,
            Constant::False => Value::FALSE,
            Constant::True => Value::TRUE,
            Constant::Ellipsis => Value::ELLIPSIS,
            Constant::Str(text) => self.heap.alloc_str(text)?,
            Constant::Bytes(bytes) => {
                self.reserve(bytes.len())?;
                let data = bytes.as_slice().into();
                self.heap.try_alloc(Bytes { data })?
            }
            Constant::Int(digits) => parse_int(&self.heap, digits)?,
            // This also turns every NaN into the only one that a value can have.
            Constant::Float(bits) => Value::float(f64::from_bits(*bits)),
            // The entries are objects already. So a program with small constants stays
            // small, even if its tuples contain each other many times.
            Constant::Tuple(entries) => {
                let entry = |&entry: &u32| {
                    let index = first.checked_add(usize::try_from(entry).ok()?)?;
                    self.interpreter.constants.get(index).copied()
                };
                let items: Option<Vec<Value>> = entries.iter().map(entry).collect();
                self.heap.alloc_tuple(&items.ok_or_else(Raised::unset)?)?
            }
        })
    }

    fn load_function(
        &mut self,
        function: &Function,
        tables: &Tables,
        file: &Arc<str>,
        memory: &mut Memory,
    ) -> Result<Code, Raised> {
        let doc = match &function.doc {
            Some(doc) => self.heap.alloc_str(doc)?,
            None => Value::NONE,
        };
        // This keeps the text alive. No instruction refers to it.
        self.interpreter.constants.push(doc);
        let is_plain = function.kind == FunctionKind::Plain
            && function.keyword_only == 0
            && !function.has_rest
            && !function.has_keywords
            && function.free.is_empty()
            // Explicit globals require the function's own builtins on the frame.
            && self.heap.get::<Dict>(tables.module).is_none();
        let is_class_body = function.is_class_body();
        let super_method = if function.positional == 0 || is_class_body {
            None
        } else {
            // The function starts with an instruction for each parameter that needs a cell. It
            // puts the cell into the register of the parameter.
            let first_in_cell = function
                .instructions
                .iter()
                .take_while(|instruction| instruction.op == Op::MakeCell)
                .any(|instruction| instruction.a == 0 && instruction.b != 0);
            let class_cell_register = function
                .free
                .iter()
                .position(|name| name == "__class__")
                .and_then(|index| u16::try_from(usize::from(function.first_free) + index).ok());
            Some(SuperMethod {
                first_in_cell,
                class_cell_register,
            })
        };
        let mut instructions = Vec::new();
        memory.reserve(&mut instructions, function.instructions.len())?;
        for &instruction in &function.instructions {
            instructions.push(tables.link(instruction)?);
        }
        let mut sites = Vec::new();
        memory.reserve(&mut sites, function.sites.len())?;
        for &name in &function.sites {
            sites.push(Site::new(tables.name(name).ok_or_else(too_many_programs)?));
        }
        Ok(Code {
            module: tables.module,
            id: CodeId(
                u32::try_from(self.interpreter.codes.len()).map_err(|_| Raised::memory_error())?,
            ),
            kind: function.kind,
            handlers: copy_slice(memory, &function.handlers)?,
            name: copy_text(memory, &function.name)?,
            qualified_name: copy_text(memory, &function.qualified_name)?,
            doc,
            file: Arc::clone(file),
            plain_count: if is_plain {
                function.positional.into()
            } else {
                Code::NEVER_PLAIN
            },
            positional_only: function.positional_only,
            positional: function.positional,
            keyword_only: function.keyword_only,
            has_rest: function.has_rest,
            has_keywords: function.has_keywords,
            scope: if self.interpreter.codes.len() == tables.first_code {
                super::Scope::Module
            } else if is_class_body {
                super::Scope::Class
            } else {
                super::Scope::Function
            },
            super_method,
            registers: function.registers,
            locals: copy_names(memory, &function.locals)?,
            first_free: function.first_free,
            free: copy_names(memory, &function.free)?,
            sites,
            instructions,
            lines: copy_slice(memory, &function.lines)?,
        })
    }
}

/// Check the last position too, even if no instruction references it.
fn check_range(first: usize, count: usize) -> Result<(), Raised> {
    if let Some(last) = count.checked_sub(1) {
        first
            .checked_add(last)
            .and_then(|index| i32::try_from(index).ok())
            .ok_or_else(too_many_programs)?;
    }
    Ok(())
}

fn copy_slice<T: Copy>(memory: &mut Memory, source: &[T]) -> Result<Vec<T>, Raised> {
    let mut values = Vec::new();
    memory.reserve(&mut values, source.len())?;
    values.extend_from_slice(source);
    Ok(values)
}

fn copy_text(memory: &mut Memory, text: &str) -> Result<String, Raised> {
    String::from_utf8(copy_slice(memory, text.as_bytes())?).map_err(|_| Raised::unset())
}

fn copy_names(memory: &mut Memory, source: &[String]) -> Result<Vec<String>, Raised> {
    let mut names = Vec::new();
    memory.reserve(&mut names, source.len())?;
    for name in source {
        names.push(copy_text(memory, name)?);
    }
    Ok(names)
}

/// Where the contents of one program are in the tables of the engine.
struct Tables {
    module: Value,
    first_constant: usize,
    first_code: usize,
    globals: Vec<usize>,
    /// The numbers of the names of attributes, registered modules and variables in class bodies.
    names: Vec<Symbol>,
}

impl Tables {
    fn name(&self, index: u32) -> Option<Symbol> {
        self.names.get(usize::try_from(index).ok()?).copied()
    }

    /// Changes an index into a table of the program to one of the engine.
    #[allow(
        clippy::too_many_lines,
        reason = "one list shows that every instruction has been considered"
    )]
    fn link(&self, instruction: Instruction) -> Result<LinkedInstruction, Raised> {
        let Instruction { op, a, .. } = instruction;
        let index = || usize::try_from(instruction.value()).ok();
        // Do not add a `_` arm. An index that stays unchanged here leads to
        // invalid memory access.
        let index = match op {
            Op::LoadConst | Op::KeywordNames => {
                index().and_then(|index| self.first_constant.checked_add(index))
            }
            Op::MakeFunction => index().and_then(|index| self.first_code.checked_add(index)),
            Op::LoadGlobal | Op::StoreGlobal | Op::DeleteGlobal => {
                let operand = index().and_then(|index| self.globals.get(index)).copied();
                if self.module != Value::UNSET {
                    // Main keeps its branch-free global handlers. Namespace
                    // operations use nonnegative symbols for class locals and
                    // complemented symbols for globals in the defining module.
                    let op = match op {
                        Op::LoadGlobal => Op::LoadNamespace,
                        Op::StoreGlobal => Op::StoreNamespace,
                        _ => Op::DeleteNamespace,
                    };
                    let symbol = operand
                        .and_then(|n| i32::try_from(n).ok())
                        .ok_or_else(too_many_programs)?;
                    return Ok(LinkedInstruction(Instruction::wide(op, a, !symbol)));
                }
                operand
            }
            Op::LoadInt
            | Op::LoadSpecial
            | Op::Move
            | Op::CheckLocal
            | Op::Add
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
            | Op::Ge
            | Op::Neg
            | Op::Not
            | Op::Jump
            | Op::JumpIfFalse
            | Op::JumpIfTrue
            | Op::Call
            | Op::Return
            | Op::DeleteLocal
            | Op::MakeCell
            | Op::LoadCell
            | Op::StoreCell
            | Op::DeleteCell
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
            | Op::Is
            | Op::IsNot
            | Op::In
            | Op::NotIn
            | Op::Pos
            | Op::Invert
            | Op::GetIter
            | Op::ForIter
            | Op::Unpack
            | Op::UnpackRest
            | Op::BuildList
            | Op::BuildTuple
            | Op::BuildSet
            | Op::BuildString
            | Op::BuildDict
            | Op::ListAppend
            | Op::SetAdd
            | Op::DictSet
            | Op::ListExtend
            | Op::SetUpdate
            | Op::DictUpdate
            | Op::KeywordsUpdate
            | Op::ListToTuple
            | Op::FormatValue
            | Op::BuildSlice
            | Op::GetItem
            | Op::SetItem
            | Op::DeleteItem
            | Op::GetAttr
            | Op::SetAttr
            | Op::LoadMethod
            | Op::CallMethod
            | Op::CallKeywords
            | Op::CallSpread
            | Op::SetDefaults
            | Op::SetKeywordDefaults
            | Op::SetAnnotations
            | Op::SetClosure
            | Op::MakeClass
            | Op::JumpIfSet
            | Op::RaiseAssertion
            | Op::Raise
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
            | Op::ImportFrom => return Ok(LinkedInstruction(instruction)),
            Op::Import
            | Op::DeleteAttr
            | Op::LoadNamespace
            | Op::StoreNamespace
            | Op::DeleteNamespace => index()
                .and_then(|index| self.names.get(index))
                .and_then(|name| usize::try_from(name.0).ok()),
        };
        index
            .and_then(|index| i32::try_from(index).ok())
            .map(|index| LinkedInstruction(Instruction::wide(op, a, index)))
            .ok_or_else(too_many_programs)
    }
}

/// The instructions can only address about two billion entries in each table.
pub(super) fn too_many_programs() -> Raised {
    Raised::new(
        ErrorKind::NotImplementedError,
        "the engine has loaded too many programs",
    )
}

#[test]
fn only_import_links_its_name_to_a_wide_symbol() {
    let tables = Tables {
        module: Value::UNSET,
        first_constant: 0,
        first_code: 0,
        globals: vec![],
        names: vec![Symbol(70_000)],
    };
    let import = tables.link(Instruction::wide(Op::Import, 1, 0)).unwrap();
    assert_eq!(
        import.instruction(),
        Instruction::wide(Op::Import, 1, 70_000)
    );
    assert!(tables.link(Instruction::wide(Op::Import, 1, 1)).is_err());
    let from = Instruction::abc(Op::ImportFrom, 0, 1, 2);
    assert_eq!(tables.link(from).unwrap().instruction(), from);
}

#[test]
fn linked_indexes_reject_overflow_before_dispatch() {
    let last = usize::try_from(i32::MAX).unwrap();
    assert!(check_range(last, 1).is_ok());
    assert!(check_range(last, 2).is_err());
    assert!(check_range(usize::MAX, 2).is_err());
    let tables = Tables {
        module: Value::UNSET,
        first_constant: usize::MAX,
        first_code: usize::MAX,
        globals: vec![usize::MAX],
        names: vec![Symbol(u32::MAX)],
    };
    for op in [Op::LoadConst, Op::KeywordNames, Op::MakeFunction] {
        assert!(tables.link(Instruction::wide(op, 0, 1)).is_err());
    }
    for op in [
        Op::LoadGlobal,
        Op::StoreNamespace,
        Op::LoadNamespace,
        Op::DeleteNamespace,
    ] {
        assert!(tables.link(Instruction::wide(op, 0, 0)).is_err());
    }
    let module = Tables {
        module: Value::NONE,
        ..tables
    };
    for op in [Op::LoadGlobal, Op::StoreGlobal, Op::DeleteGlobal] {
        assert!(module.link(Instruction::wide(op, 0, 0)).is_err());
    }
}
