//! Storage retained by a Python code object.

use kringel_bytecode::{Constant, Function, Program, VerifiedProgram};

use super::{HeapType, Trace, TypeId};
use crate::memory::Memory;
use crate::value::Value;

/// One freshly compiled program. The linker can clone it temporarily while
/// preparing the engine's own instructions and constants.
pub struct CodeObject {
    pub program: VerifiedProgram,
    // These tables are immutable. Count them once, even across collections.
    buffers: usize,
    identity_charge: usize,
}

impl CodeObject {
    pub(crate) fn new(program: VerifiedProgram) -> Self {
        Self {
            buffers: program_buffers(program.program()),
            identity_charge: size_of::<[usize; 2]>() + size_of::<Program>(),
            program,
        }
    }

    /// Call after publishing the first link, in place of charging its weak
    /// key. The key keeps the Arc allocation alive after the tables drop.
    pub(crate) fn transfer_identity_charge(&mut self, memory: &mut Memory) {
        memory.adopt_from_heap(std::mem::take(&mut self.identity_charge));
    }
}

impl HeapType for CodeObject {
    const TYPE: TypeId = TypeId::CODE;
}

// SAFETY: Bytecode contains only Rust data. References between constants
// are table indexes, and the linked Python values live in the interpreter.
unsafe impl Trace for CodeObject {
    fn trace(&self, _visit: &mut dyn FnMut(Value)) {}

    fn owned_bytes(&self) -> usize {
        self.buffers.saturating_add(self.identity_charge)
    }
}

fn program_buffers(program: &Program) -> usize {
    let Program {
        file_name,
        globals,
        names,
        constants,
        functions,
    } = program;
    file_name
        .capacity()
        .saturating_add(strings(globals))
        .saturating_add(strings(names))
        .saturating_add(table(constants, constant_buffer))
        .saturating_add(table(functions, function_buffers))
}

fn table<T>(items: &Vec<T>, nested: impl Fn(&T) -> usize) -> usize {
    items
        .iter()
        .map(nested)
        .fold(capacity(items), usize::saturating_add)
}

const fn capacity<T>(items: &Vec<T>) -> usize {
    items.capacity().saturating_mul(size_of::<T>())
}

fn strings(names: &Vec<String>) -> usize {
    table(names, String::capacity)
}

const fn constant_buffer(constant: &Constant) -> usize {
    match constant {
        Constant::None
        | Constant::False
        | Constant::True
        | Constant::Ellipsis
        | Constant::Float(_) => 0,
        Constant::Str(text) | Constant::Int(text) => text.capacity(),
        Constant::Bytes(bytes) => bytes.capacity(),
        Constant::Tuple(indexes) => capacity(indexes),
    }
}

fn function_buffers(function: &Function) -> usize {
    function
        .name
        .capacity()
        .saturating_add(function.qualified_name.capacity())
        .saturating_add(function.doc.as_ref().map_or(0, String::capacity))
        .saturating_add(strings(&function.locals))
        .saturating_add(strings(&function.free))
        .saturating_add(capacity(&function.handlers))
        .saturating_add(capacity(&function.sites))
        .saturating_add(capacity(&function.instructions))
        .saturating_add(capacity(&function.lines))
}
