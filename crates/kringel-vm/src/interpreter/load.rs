//! Loading programs into the tables of the engine.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "a file and the tables of the engine are far smaller than usize"
)]

use std::sync::Arc;

use kringel_bytecode::{Constant, Function, FunctionKind, Instruction, Op, VerifiedProgram};

use super::{Code, Interpreter, Site, SuperMethod};
use crate::error::{ErrorKind, Raised};
use crate::heap::Bytes;
use crate::int::parse_int;
use crate::types::shape::Symbol;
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

    /// Assigns a global like a program does.
    pub fn set_global(&mut self, name: Symbol, value: Value) -> Result<(), Raised> {
        let slot = self.global_slot(name)?;
        if let (Some(global), Some(is_own)) =
            (self.globals.get_mut(slot), self.is_own.get_mut(slot))
        {
            *global = value;
            *is_own = true;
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
        for text in &program.globals {
            let name = self.intern(text);
            // Most programs never name an exception. Allocate its class object
            // only when linking the first reference, including a shadowed name.
            if text.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
                && self.interpreter.built_ins.position(name).is_none()
                && let Some(kind) = ErrorKind::ALL.iter().find(|kind| kind.class_name() == text)
            {
                self.interpreter
                    .set_built_in(name, self.type_value(kind.type_id()))?;
            }
            globals.push(self.interpreter.global_slot(name)?);
        }
        let names: Vec<Symbol> = program.names.iter().map(|name| self.intern(name)).collect();
        let tables = Tables {
            first_constant: self.interpreter.constants.len(),
            first_code: self.interpreter.codes.len(),
            globals,
            names,
        };
        for constant in &program.constants {
            let value = self.load_constant(constant, tables.first_constant)?;
            self.interpreter.constants.push(value);
        }
        let file: Arc<str> = program.file_name.as_str().into();
        for function in &program.functions {
            let code = self.load_function(function, &tables, &file)?;
            debug_assert!(code.handlers.is_sorted_by_key(|handler| handler.start));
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
                self.heap.alloc(Bytes { data })
            }
            Constant::Int(digits) => parse_int(&self.heap, digits),
            // This also turns every NaN into the only one that a value can have.
            Constant::Float(bits) => Value::float(f64::from_bits(*bits)),
            // The entries are objects already. So a program with small constants stays
            // small, even if its tuples contain each other many times.
            Constant::Tuple(entries) => {
                let entry = |&entry: &u32| {
                    let index = first + usize::try_from(entry).ok()?;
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
            && function.free.is_empty();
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
        let instructions = function.instructions.iter();
        let sites = function.sites.iter();
        Ok(Code {
            id: CodeId(
                u32::try_from(self.interpreter.codes.len()).map_err(|_| Raised::memory_error())?,
            ),
            kind: function.kind,
            handlers: function.handlers.clone(),
            name: function.name.clone(),
            qualified_name: function.qualified_name.clone(),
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
            is_class_body,
            super_method,
            registers: function.registers,
            locals: function.locals.clone(),
            first_free: function.first_free,
            free: function.free.clone(),
            sites: sites
                .map(|&name| tables.name(name).map(Site::new))
                .collect::<Option<_>>()
                .ok_or_else(too_many_programs)?,
            instructions: instructions
                .map(|&instruction| tables.link(instruction))
                .collect::<Result<_, _>>()?,
            lines: function.lines.clone(),
        })
    }
}

/// Where the contents of one program are in the tables of the engine.
struct Tables {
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
