//! The only place that frees objects.

#![allow(unsafe_code, reason = "the heap cannot check that all roots are there")]

use crate::vm::Vm;

impl Vm {
    /// Frees every object that no root holds. [`Vm::maybe_collect`] decides when.
    pub(crate) fn collect(&mut self) {
        let (heap, interpreter, others) = self.heap_and_roots();
        // SAFETY: The roots are all values of the engine by rule 4. Built-in code that
        // holds others follows the rule in the documentation of `Vm::maybe_collect`.
        unsafe { heap.collect(interpreter.roots().chain(others)) };
    }
}
