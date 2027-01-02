//! The heap and interpreter share one account. Only the engine thread
//! changes the balance. A `StopHandle` on another thread can set the stop
//! bit, but cannot read or change the balance.
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::error::Raised;
use crate::heap::Interrupt;

/// Used for temporary storage and operations with no engine limit.
pub static UNTRACKED: Interrupt = Interrupt::with_memory_limit(usize::MAX);

#[derive(Debug)]
pub struct Budget {
    limit: usize,
    used: AtomicUsize,
}

impl Budget {
    pub(crate) const fn new(limit: usize) -> Self {
        Self {
            limit,
            used: AtomicUsize::new(0),
        }
    }
}

impl Interrupt {
    #[inline]
    pub(crate) const fn tracks_memory(&self) -> bool {
        self.budget.limit != usize::MAX
    }

    pub(crate) fn retained(&self) -> usize {
        self.budget.used.load(Ordering::Relaxed)
    }

    /// Check a proposed growth before requesting storage. This also covers
    /// the old buffer while its replacement is being allocated.
    pub(crate) fn check_memory(&self, bytes: usize) -> Result<(), Raised> {
        if self.tracks_memory() && bytes > self.budget.limit.saturating_sub(self.retained()) {
            return Err(self.deny_memory());
        }
        Ok(())
    }

    #[inline]
    pub(crate) fn charge_memory(&self, bytes: usize) -> Result<(), Raised> {
        if self.tracks_memory() {
            self.add_memory(bytes)?;
        }
        Ok(())
    }

    fn add_memory(&self, bytes: usize) -> Result<(), Raised> {
        let next = self
            .retained()
            .checked_add(bytes)
            .filter(|&used| used <= self.budget.limit)
            .ok_or_else(|| self.deny_memory())?;
        self.budget.used.store(next, Ordering::Relaxed);
        Ok(())
    }

    /// Grow a retained buffer. Keep the old contents until the replacement
    /// fits, including any spare capacity the allocator supplied.
    pub(crate) fn reserve_storage<T>(
        &self,
        items: &mut Vec<T>,
        extra: usize,
    ) -> Result<(), Raised> {
        if extra <= items.capacity().saturating_sub(items.len()) {
            return Ok(());
        }
        if !self.tracks_memory() {
            return items.try_reserve(extra).map_err(|_| Raised::memory_error());
        }
        let count = items
            .len()
            .checked_add(extra)
            .ok_or_else(|| self.deny_memory())?;
        let capacity = count.max(items.capacity().saturating_mul(2));
        self.check_memory(capacity.saturating_mul(size_of::<T>()))?;
        let mut replacement = Vec::new();
        replacement
            .try_reserve_exact(capacity)
            .map_err(|_| Raised::memory_error())?;
        self.charge_memory(replacement.capacity().saturating_mul(size_of::<T>()))?;
        let old = items.capacity().saturating_mul(size_of::<T>());
        replacement.append(items);
        *items = replacement;
        self.release_memory(old);
        Ok(())
    }

    pub(crate) fn release_memory(&self, bytes: usize) {
        if self.tracks_memory() {
            let old = self.retained();
            debug_assert!(old >= bytes);
            self.budget
                .used
                .store(old.saturating_sub(bytes), Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{error::Raised, heap::Interrupt};

    #[test]
    fn memory_denial_survives_nested_calls_and_leaves_the_stop_bit_alone() {
        let account = Interrupt::with_memory_limit(11);
        account.charge_memory(11).unwrap();
        assert_eq!(account.retained(), 11);
        assert!(matches!(account.charge_memory(1), Err(Raised::Stopped)));
        assert!(account.is_stop_requested());
        assert_eq!(account.retained(), 11);
        account.request_stop();
        assert!(account.take_memory_denial());
        assert!(account.is_stop_requested());
        account.clear_stop();
        assert!(!account.is_stop_requested());
        account.release_memory(9);
        account.charge_memory(9).unwrap();
        assert!(account.charge_memory(usize::MAX).is_err());
        assert_eq!(account.retained(), 11);
    }
}

#[cfg(test)]
mod entries {
    use crate::interpreter::programs::{abc, module, program, wide};
    use crate::{Engine, HostError, Limit, RunError, Vm};
    use kringel_bytecode::Op;

    #[test]
    fn setup_and_linking_share_a_budget_and_failed_staging_is_refunded() {
        let options = || Engine::builder().options;
        assert!(matches!(
            Vm::try_new(options(), 1),
            Err(RunError::Limit(Limit::Memory))
        ));
        let mut vm = Vm::try_new(options(), usize::MAX - 1).unwrap();
        let body = module(1, vec![wide(Op::LoadInt, 0, 7), abc(Op::Return, 0, 0, 0)]);
        let code = program(&[], vec![], vec![body]);
        let setup = vm.interrupt().retained();
        vm.run(&code).unwrap();
        let linked = vm.interrupt().retained();
        assert!(linked > setup);
        // Setup can peak above the final linked size while the symbol
        // table grows. Leave one byte too little only after setup.
        let mut vm = Vm::try_new(options(), usize::MAX - 1).unwrap();
        let held = usize::MAX.strict_sub(linked);
        vm.interrupt().charge_memory(held).unwrap();
        assert_eq!(vm.run(&code), Err(RunError::Limit(Limit::Memory)));
        assert!(vm.interrupt().retained().strict_sub(held) < linked);
        assert!(vm.check_stop().is_ok());
        assert_eq!(vm.run(&code), Err(RunError::Limit(Limit::Memory)));
        assert_eq!(vm.with_entry::<_, RunError>(|_| Ok(42)), Ok(42));
        vm.interrupt().release_memory(held);
        vm.run(&code).unwrap();
    }

    #[test]
    fn an_ignored_denial_beats_a_simultaneous_stop_once() {
        let mut vm = Vm::try_new(Engine::builder().options, usize::MAX - 1).unwrap();
        let result = vm.with_entry::<_, HostError>(|vm| {
            vm.interrupt().request_stop();
            let _ = vm.interrupt().charge_memory(usize::MAX);
            assert!(vm.check_stop().is_err());
            Ok(())
        });
        assert!(matches!(
            result,
            Err(HostError::Run(RunError::Limit(Limit::Memory)))
        ));
        assert_eq!(vm.with_entry::<_, RunError>(|_| Ok(())), Ok(()));
    }
}
