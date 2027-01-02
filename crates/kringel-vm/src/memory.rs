//! Storage retained by one engine across entries.

use crate::error::Raised;
use crate::heap::Interrupt;
use std::sync::Arc;

/// Tracks a group of retained buffers, including spare slots. An attached
/// account shares the engine limit with the heap and other groups.
pub struct Memory {
    used: usize,
    limit: usize,
    account: Option<Arc<Interrupt>>,
}

impl Memory {
    pub const fn new(limit: usize) -> Self {
        Self {
            used: 0,
            limit,
            account: None,
        }
    }

    /// Include capacity allocated before the account was attached.
    pub(crate) fn attach(&mut self, account: &Arc<Interrupt>) -> Result<(), Raised> {
        debug_assert!(self.account.is_none());
        if account.tracks_memory() {
            account.charge_memory(self.used)?;
            self.account = Some(Arc::clone(account));
        }
        Ok(())
    }

    pub(crate) fn storage(&self) -> &Interrupt {
        self.account.as_deref().unwrap_or(&crate::budget::UNTRACKED)
    }

    pub(crate) const fn account(&self) -> Option<&Arc<Interrupt>> {
        self.account.as_ref()
    }

    /// Make room for more entries in a persistent table. Start with an empty
    /// vector and route all its growth through the same account.
    pub fn reserve<T>(&mut self, values: &mut Vec<T>, additional: usize) -> Result<(), Raised> {
        let needed = values
            .len()
            .checked_add(additional)
            .ok_or_else(Raised::memory_error)?;
        if needed <= values.capacity() {
            return Ok(());
        }
        let capacity = needed.max(values.capacity().saturating_mul(2));
        let _ = self.with_capacity::<T>(capacity)?;
        if let Some(account) = &self.account {
            account.check_memory(capacity.saturating_mul(size_of::<T>()))?;
        }
        // Keep the original buffer intact until the replacement fits. The
        // allocator can give us more slots than requested.
        let mut replacement = Vec::new();
        replacement
            .try_reserve_exact(capacity)
            .map_err(|_| Raised::memory_error())?;
        let peak = self.with_capacity::<T>(replacement.capacity())?;
        let old = values
            .capacity()
            .checked_mul(size_of::<T>())
            .ok_or_else(Raised::memory_error)?;
        let retained = peak.checked_sub(old).ok_or_else(Raised::memory_error)?;
        if let Some(account) = &self.account {
            account.charge_memory(replacement.capacity().saturating_mul(size_of::<T>()))?;
        }
        replacement.append(values);
        *values = replacement;
        if let Some(account) = &self.account {
            account.release_memory(old);
        }
        self.used = retained;
        Ok(())
    }

    /// Keep charges for a pending link separate until all its buffers are ready.
    pub fn staging(&self) -> Self {
        Self {
            used: 0,
            limit: self.limit.saturating_sub(self.used),
            account: self.account.clone(),
        }
    }

    /// The staged allocations have already been charged. Transfer their
    /// ownership to the interpreter so dropping the staging area keeps them.
    pub fn commit(&mut self, mut pending: Self) -> Result<usize, Raised> {
        self.used = self.with_capacity::<u8>(pending.used)?;
        Ok(std::mem::take(&mut pending.used))
    }

    /// The heap takes over a buffer. The shared account still owns it.
    pub(crate) const fn transfer(&mut self, bytes: usize) {
        debug_assert!(self.used >= bytes);
        self.used = self.used.saturating_sub(bytes);
    }

    /// Take over storage already charged to the same engine by a heap object.
    pub(crate) const fn adopt_from_heap(&mut self, bytes: usize) {
        debug_assert!(bytes <= self.limit.saturating_sub(self.used));
        self.used = self.used.saturating_add(bytes);
    }

    pub(crate) fn release(&mut self, bytes: usize) {
        self.transfer(bytes);
        if let Some(account) = &self.account {
            account.release_memory(bytes);
        }
    }

    #[cfg(test)]
    pub(crate) const fn used(&self) -> usize {
        self.used
    }

    #[cfg(test)]
    pub(crate) const fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
    }

    /// Count a fixed allocation before creating it.
    pub fn charge(&mut self, bytes: usize) -> Result<(), Raised> {
        let next = self.with_capacity::<u8>(bytes)?;
        if let Some(account) = &self.account {
            account.charge_memory(bytes)?;
        }
        self.used = next;
        Ok(())
    }

    fn with_capacity<T>(&self, capacity: usize) -> Result<usize, Raised> {
        capacity
            .checked_mul(size_of::<T>())
            .and_then(|bytes| self.used.checked_add(bytes))
            .filter(|&total| total <= self.limit)
            .ok_or_else(Raised::memory_error)
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        self.release(self.used);
    }
}

#[cfg(test)]
mod tests {
    use super::Memory;
    use crate::Engine;
    use crate::interpreter::programs::{abc, module, program, wide};
    use kringel_bytecode::Op;

    #[test]
    fn global_storage_survives_entries_and_moves_with_the_engine() {
        let mut engine = Engine::builder().build();
        let other = Engine::builder().build();
        let start = other.0.interpreter.memory.used;
        let names: Vec<_> = (0..256).map(|i| format!("name{i}")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let body = module(1, vec![wide(Op::LoadInt, 0, 7), abc(Op::Return, 0, 0, 0)]);
        let code = program(&names, vec![], vec![body]);
        engine.run(&code).unwrap();
        let grown = engine.0.interpreter.memory.used;
        assert!(grown > start);
        std::thread::spawn(move || {
            engine.run(&code).unwrap();
            assert_eq!(engine.0.interpreter.memory.used, grown);
        })
        .join()
        .unwrap();
        assert_eq!(other.0.interpreter.memory.used, start);
    }

    #[test]
    fn a_failed_second_reservation_does_not_publish_a_global_slot() {
        let mut engine = Engine::builder().build();
        let vm = &mut engine.0;
        let mut table = crate::interpreter::Interpreter::new();
        table.memory.limit = table
            .memory
            .used
            .strict_add(size_of::<crate::value::Value>());
        let name = vm.intern("pending").unwrap();
        let value = crate::value::Value::NONE;
        assert!(table.set_global(name, value).is_err());
        assert_eq!(table.global(name), crate::value::Value::UNSET);
        assert_eq!(table.memory.used, table.memory.limit);
        table.memory.limit = usize::MAX;
        table.set_global(name, value).unwrap();
        assert_eq!(table.global(name), value);
    }

    #[test]
    fn failed_link_leaves_the_previous_docstring_and_space_for_a_retry() {
        use crate::interpreter::programs::{Output, fib};
        use crate::{ErrorKind, RunError};
        use kringel_bytecode::Constant;

        let mut body = module(1, vec![wide(Op::LoadInt, 0, 7), abc(Op::Return, 0, 0, 0)]);
        body.doc = Some("previous".into());
        let first = program(&[], vec![], vec![body]);
        let mut candidate = fib(3).program().clone();
        candidate
            .globals
            .extend(["new_name".into(), "KeyError".into()]);
        candidate.constants.push(Constant::Str("pending".into()));
        let second = candidate.verify().unwrap();
        let create = || {
            Engine::builder()
                .program_limit(2)
                .output(Output::default())
                .build()
        };
        let mut reference = create();
        reference.run(&first).unwrap();
        reference.run(&second).unwrap();
        let complete = reference.0.interpreter.memory.used;

        let mut engine = create();
        engine.run(&first).unwrap();
        let doc = engine.0.intern("__doc__").unwrap();
        let previous = engine.0.interpreter.global(doc);
        // Deny the final allocation of the second function.
        engine.0.interpreter.memory.limit = complete.checked_sub(1).unwrap();
        let Err(RunError::Python(error)) = engine.run(&second) else {
            panic!("expected the link to run out of memory");
        };
        assert_eq!(error.kind, Some(ErrorKind::MemoryError));
        engine.0.collect();
        assert_eq!(engine.0.interpreter.global(doc), previous);
        let exception = engine.0.intern("KeyError").unwrap();
        assert_eq!(
            engine.0.interpreter.global(exception),
            crate::value::Value::UNSET
        );
        engine.run(&first).unwrap();
        engine.0.interpreter.memory.limit = complete;
        engine.run(&second).unwrap();
        assert_eq!(engine.0.interpreter.memory.used, complete);
        assert!(matches!(engine.run(&fib(1)), Err(RunError::Limit(_))));
    }

    #[test]
    fn failing_to_root_a_module_keeps_the_parent_and_registry_unchanged() {
        use crate::{ErrorKind, HostError, Module, RunError};

        let mut engine = Engine::builder().collect_always(true).build();
        let mut pkg = Module::new("pkg");
        pkg.value("child", 123).unwrap();
        let parent = engine.register(pkg).unwrap();
        let value = engine.0.interpreter.handles.resolve(&parent).unwrap();
        let previous = engine.0.get_attr_str(value, "child").unwrap();
        engine.0.interpreter.memory.limit = engine.0.interpreter.memory.used;
        let Err(HostError::Run(RunError::Python(error))) =
            engine.register(Module::new("pkg.child"))
        else {
            panic!("expected the handle table to run out of memory");
        };
        assert_eq!(error.kind, Some(ErrorKind::MemoryError));
        engine.collect().unwrap();
        assert_eq!(engine.0.get_attr_str(value, "child"), Ok(previous));
        assert!(engine.0.import_module("pkg.child").is_err());
        engine.0.interpreter.memory.limit = usize::MAX;
        engine.register(Module::new("pkg.child")).unwrap();
    }

    #[test]
    fn growth_charges_spare_capacity_and_releases_the_old_buffer() {
        let mut memory = Memory::new(12);
        let mut values = Vec::<u8>::new();
        memory.reserve(&mut values, 4).unwrap();
        assert_eq!(memory.used, 4);
        values.extend([1, 2, 3, 4]);
        memory.reserve(&mut values, 1).unwrap();
        assert_eq!(memory.used, 8);
        assert_eq!(values, [1, 2, 3, 4]);
        values.clear();
        memory.reserve(&mut values, 8).unwrap();
        assert_eq!(memory.used, 8);

        let mut other = Vec::<u16>::new();
        memory.reserve(&mut other, 2).unwrap();
        assert_eq!(memory.used, 12);
    }

    #[test]
    fn failed_replacement_preserves_contents_capacity_and_charge() {
        let mut memory = Memory::new(11);
        let mut values = Vec::<u8>::new();
        memory.reserve(&mut values, 4).unwrap();
        values.extend([1, 2, 3, 4]);
        // A replacement needs space for the original four bytes and eight new ones.
        assert!(memory.reserve(&mut values, 1).is_err());
        assert_eq!(values, [1, 2, 3, 4]);
        assert_eq!(values.capacity(), 4);
        assert_eq!(memory.used, 4);
        assert!(memory.reserve(&mut values, usize::MAX).is_err());
        assert_eq!(memory.used, 4);
    }

    #[test]
    fn impossible_layouts_do_not_consume_space() {
        let mut memory = Memory::new(usize::MAX);
        let mut values = Vec::<u64>::new();
        assert!(memory.reserve(&mut values, usize::MAX).is_err());
        assert!(memory.reserve(&mut values, usize::MAX / 8).is_err());
        assert_eq!(memory.used, 0);
        assert_eq!(values.capacity(), 0);
    }
}
