//! A host can retain a Python object without borrowing its engine.

use std::fmt;
use std::io;
use std::sync::{Arc, Weak};

use crate::error::{ErrorKind, Raised, RunError};
use crate::memory::Memory;
use crate::value::Value;
use crate::{ConfiguredEngine, ConversionError};

/// Keeps an object alive in its engine. Cloning a handle keeps the same object.
///
/// Dropping the last handle permits collection. It never runs Python.
/// Handles can outlive their engine, but cannot be used in a different one.
#[derive(Clone, Debug)]
pub struct Handle {
    slot: usize,
    token: Arc<()>,
}

impl Handle {
    /// Returns whether this engine owns the object.
    #[must_use]
    pub fn belongs_to<C>(&self, engine: &ConfiguredEngine<C>) -> bool {
        engine.0.interpreter.handles.resolve(self).is_ok()
    }
}

/// A failure at the boundary between the host and Python.
#[derive(Debug)]
pub enum HostError {
    /// No global or built-in with this name exists.
    UnknownGlobal(String),
    /// A keyword name appeared twice in the host argument list.
    DuplicateKeyword(String),
    /// An invalid module, member or registration target.
    Registration(String),
    /// The handle belongs to another engine.
    InvalidHandle,
    /// An argument or result could not be converted.
    Conversion(ConversionError),
    /// Execution failed inside the engine.
    Run(RunError),
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownGlobal(name) => write!(f, "unknown global {name:?}"),
            Self::DuplicateKeyword(name) => write!(f, "repeated keyword argument {name:?}"),
            Self::Registration(message) => f.write_str(message),
            Self::InvalidHandle => f.write_str("the handle belongs to another engine"),
            Self::Conversion(error) => error.fmt(f),
            Self::Run(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for HostError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Conversion(error) => Some(error),
            Self::Run(error) => Some(error),
            _ => None,
        }
    }
}

impl crate::vm::Vm {
    pub(crate) fn host_global(&mut self, name: &str) -> Result<Value, HostError> {
        if let Some(value) = self
            .find_symbol(name)
            .map(|symbol| self.interpreter.global(symbol))
            .filter(|&value| value != Value::UNSET)
        {
            return Ok(value);
        }
        if let Some(value) = self
            .dynamic_builtin(name)
            .map_err(|error| HostError::Run(self.run_error(error)))?
        {
            return Ok(value);
        }
        // The host can request an exception class before linking any program.
        let kind = ErrorKind::ALL
            .iter()
            .find(|kind| kind.class_name() == name)
            .ok_or_else(|| HostError::UnknownGlobal(name.to_owned()))?;
        self.try_type_value(kind.type_id())
            .map_err(|error| HostError::Run(self.run_error(error)))
    }
}

impl<C> ConfiguredEngine<C> {
    /// Retains a global from the main module, falling back to built-ins.
    /// Later assignments to that name do not change the retained object.
    ///
    /// # Errors
    ///
    /// Returns an error if the name is missing or the root table cannot grow.
    pub fn get(&mut self, name: &str) -> Result<Handle, HostError> {
        let value = self.0.host_global(name)?;
        let interpreter = &mut self.0.interpreter;
        interpreter
            .handles
            .insert(value, &mut interpreter.memory)
            .map_err(|error| HostError::Run(self.0.run_error(error)))
    }

    /// Collects unreachable objects and runs pending generator cleanup.
    /// The stack requirements of [`Self::run`] apply on the calling thread.
    ///
    /// # Errors
    ///
    /// Returns the first cleanup failure or an error if the host stops execution.
    pub fn collect(&mut self) -> Result<(), RunError> {
        self.0.collect_idle()
    }

    /// Flushes the writer used by Python's `print`.
    ///
    /// # Errors
    ///
    /// Returns any error reported by the writer.
    pub fn flush(&mut self) -> io::Result<()> {
        self.0.output().flush()
    }
}

// Slots never move relative to one another. Only the engine holds Values.
// A free slot links to the previous head without allocating during collection.
enum Slot {
    Live(Weak<()>, Value),
    Free(Option<usize>),
}

#[derive(Default)]
pub struct Handles {
    slots: Vec<Slot>,
    free: Option<usize>,
}

// The weak pointer retains the two counters even when the last handle
// has gone. Cloning a handle does not allocate another control block.
const TOKEN_BYTES: usize = size_of::<[usize; 2]>();

impl Handles {
    pub fn insert(&mut self, value: Value, memory: &mut Memory) -> Result<Handle, Raised> {
        if self.free.is_none() && self.slots.len() == self.slots.capacity() {
            self.reclaim(memory);
        }
        if self.free.is_none() {
            memory.reserve(&mut self.slots, 1)?;
        }
        memory.charge(TOKEN_BYTES)?;
        let token = Arc::new(());
        let entry = Slot::Live(Arc::downgrade(&token), value);
        let slot = if let Some(index) = self.free {
            let item = self.slots.get_mut(index).ok_or_else(Raised::unset)?;
            let Slot::Free(next) = item else {
                return Err(Raised::unset());
            };
            self.free = *next;
            *item = entry;
            index
        } else {
            let index = self.slots.len();
            self.slots.push(entry);
            index
        };
        Ok(Handle { slot, token })
    }

    pub fn resolve(&self, handle: &Handle) -> Result<Value, HostError> {
        // Both references reserve their allocations, so the address comparison
        // also rejects handles from earlier engines and reused slots.
        match self.slots.get(handle.slot) {
            Some(Slot::Live(token, value)) if token.as_ptr() == Arc::as_ptr(&handle.token) => {
                Ok(*value)
            }
            _ => Err(HostError::InvalidHandle),
        }
    }

    fn reclaim(&mut self, memory: &mut Memory) {
        for (index, entry) in self.slots.iter_mut().enumerate() {
            // Only handles own strong references. Once zero, the count cannot
            // rise again. A concurrent drop can at most delay reclamation.
            if let Slot::Live(token, _) = entry
                && token.strong_count() == 0
            {
                *entry = Slot::Free(self.free.replace(index));
                memory.release(TOKEN_BYTES);
            }
        }
    }

    pub fn live(&mut self, memory: &mut Memory) -> impl Iterator<Item = Value> {
        self.reclaim(memory);
        self.slots.iter().filter_map(|entry| match entry {
            Slot::Live(_, value) => Some(*value),
            Slot::Free(_) => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_charged_once_until_the_last_weak_reference_is_gone() {
        let mut table = Handles::default();
        let mut memory = Memory::new(size_of::<Slot>().saturating_add(TOKEN_BYTES));
        let handle = table.insert(Value::NONE, &mut memory).unwrap();
        let last = handle.clone();
        drop(handle);
        assert_eq!(table.live(&mut memory).count(), 1);
        assert!(memory.charge(1).is_err());
        drop(last);
        assert_eq!(table.live(&mut memory).count(), 0);
        let replacement = table.insert(Value::NONE, &mut memory).unwrap();
        assert_eq!(replacement.slot, 0);
        assert!(memory.charge(1).is_err());
    }

    #[test]
    fn reusing_slots_never_changes_a_live_handle() {
        let mut table = Handles::default();
        let mut memory = Memory::new(usize::MAX);
        let first = table.insert(Value::NONE, &mut memory).unwrap();
        for n in 0..128 {
            let value = Value::from_i32(n);
            let current = table.insert(value, &mut memory).unwrap();
            assert_eq!(current.slot, 1);
            assert_eq!(table.resolve(&current).unwrap(), value);
            let wrong = Handle {
                slot: current.slot,
                token: Arc::clone(&first.token),
            };
            assert!(matches!(
                table.resolve(&wrong),
                Err(HostError::InvalidHandle)
            ));
            assert_eq!(table.resolve(&first).unwrap(), Value::NONE);
        }
        assert_eq!(table.live(&mut memory).collect::<Vec<_>>(), [Value::NONE]);
        drop(first);
        assert_eq!(table.live(&mut memory).count(), 0);
        let a = table.insert(Value::NONE, &mut memory).unwrap();
        let b = table.insert(Value::NONE, &mut memory).unwrap();
        assert_ne!(a.slot, b.slot);
        assert_eq!(table.slots.len(), 2);
    }
}
