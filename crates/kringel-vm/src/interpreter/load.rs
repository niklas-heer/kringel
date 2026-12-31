//! Loading programs into the tables of the engine.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "a file and the tables of the engine are far smaller than usize"
)]

use std::sync::Arc;

use kringel_bytecode::{Constant, Instruction, Op, VerifiedProgram};

use super::{Code, Interpreter};
use crate::error::{ErrorKind, Raised};
use crate::int::parse_int;
use crate::types::shape::Symbol;
use crate::value::Value;
use crate::vm::Vm;

/// The position of a function in the engine.
///
/// Only `Op::MakeFunction` creates one, so by rule 1 the position exists.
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
        self.built_ins.set(name, built_in)?;
        self.globals.push(Value::UNSET);
        Ok(self.globals.len() - 1)
    }

    /// Sets the value that a global has while the program does not assign it.
    pub fn set_built_in(&mut self, name: Symbol, value: Value) -> Result<(), Raised> {
        self.global_slot(name)?;
        self.built_ins.set(name, value)
    }

    pub fn set_global(&mut self, name: Symbol, value: Value) -> Result<(), Raised> {
        let slot = self.global_slot(name)?;
        if let Some(global) = self.globals.get_mut(slot) {
            *global = value;
        }
        Ok(())
    }
}

#[cfg(test)]
impl Interpreter {
    pub fn global(&self, name: Symbol) -> Value {
        let slot = self.built_ins.position(name);
        slot.and_then(|slot| self.globals.get(slot))
            .copied()
            .unwrap_or(Value::UNSET)
    }
}

impl Vm {
    /// Adds the contents of a program to the tables and returns the position of its
    /// module body in `codes`.
    pub(super) fn load(&mut self, program: &VerifiedProgram) -> Result<usize, Raised> {
        let program = program.program();
        let mut globals = Vec::with_capacity(program.globals.len());
        for name in &program.globals {
            let name = self.intern(name);
            globals.push(self.interpreter.global_slot(name)?);
        }
        let tables = Tables {
            first_constant: self.interpreter.constants.len(),
            first_code: self.interpreter.codes.len(),
            globals,
        };
        for constant in &program.constants {
            let value = match constant {
                Constant::None => Value::NONE,
                Constant::False => Value::FALSE,
                Constant::True => Value::TRUE,
                Constant::Str(text) => self.heap.alloc_str(text)?,
                Constant::Int(digits) => parse_int(&self.heap, digits),
                Constant::Ellipsis => return Err(Raised::not_supported("the constant '...'")),
                Constant::Bytes(_) => return Err(Raised::not_supported("a bytes constant")),
                Constant::Float(_) => return Err(Raised::not_supported("a float constant")),
                Constant::Tuple(_) => return Err(Raised::not_supported("a tuple constant")),
            };
            self.interpreter.constants.push(value);
        }
        let file: Arc<str> = program.file_name.as_str().into();
        for function in &program.functions {
            // A call would ignore these.
            if function.keyword_only > 0 || function.has_rest || function.has_keywords {
                return Err(Raised::not_supported("a function with special parameters"));
            }
            if !function.free.is_empty() {
                return Err(Raised::not_supported("a function with free names"));
            }
            let doc = match &function.doc {
                Some(doc) => self.heap.alloc_str(doc)?,
                None => Value::NONE,
            };
            // This keeps the text alive. No instruction refers to it.
            self.interpreter.constants.push(doc);
            let instructions = function.instructions.iter();
            let code = Code {
                name: function.name.clone(),
                qualified_name: function.qualified_name.clone(),
                doc,
                file: Arc::clone(&file),
                parameters: function.positional,
                registers: function.registers,
                locals: function.locals.clone(),
                instructions: instructions
                    .map(|&instruction| tables.link(instruction))
                    .collect::<Result<_, _>>()?,
                lines: function.lines.clone(),
            };
            self.interpreter.codes.push(Box::new(code));
        }
        let doc = program
            .functions
            .first()
            .and_then(|body| body.doc.as_deref());
        let doc = match doc {
            Some(doc) => self.heap.alloc_str(doc)?,
            None => Value::NONE,
        };
        let name = self.intern("__doc__");
        self.interpreter.set_global(name, doc)?;
        Ok(tables.first_code)
    }
}

/// Where the contents of one program are in the tables of the engine.
struct Tables {
    first_constant: usize,
    first_code: usize,
    globals: Vec<usize>,
}

impl Tables {
    /// Changes an index into a table of the program to one of the engine.
    #[allow(
        clippy::too_many_lines,
        reason = "one list shows that every instruction has been considered"
    )]
    fn link(&self, instruction: Instruction) -> Result<Instruction, Raised> {
        let Instruction { op, a, .. } = instruction;
        let index = || usize::try_from(instruction.value()).ok();
        // Do not add a `_` arm. An index that stays unchanged here leads to
        // invalid memory access.
        let index = match op {
            Op::LoadConst | Op::KeywordNames => index().map(|index| self.first_constant + index),
            Op::MakeFunction => index().map(|index| self.first_code + index),
            Op::LoadGlobal | Op::StoreGlobal | Op::DeleteGlobal => {
                index().and_then(|index| self.globals.get(index)).copied()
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
            | Op::RaiseAssertion => return Ok(instruction),
            // The engine has no table for these names yet. The main loop rejects
            // the instructions, so nothing uses the index.
            Op::DeleteAttr | Op::LoadNamespace | Op::StoreNamespace | Op::DeleteNamespace => {
                return Ok(instruction);
            }
        };
        index
            .and_then(|index| i32::try_from(index).ok())
            .map(|index| Instruction::wide(op, a, index))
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
