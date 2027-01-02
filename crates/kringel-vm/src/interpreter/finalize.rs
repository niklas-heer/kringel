//! Collection only schedules cleanup. At a safe point the VM can call Python again.

use std::io::{self, Write};

use super::ResumeInput;
use crate::error::{ErrorKind, Raised, RunError};
use crate::heap::{Generator, GeneratorState};
use crate::vm::Vm;

// Cleanup may start more generators. Limit generations, not the number of
// owners already suspended when shutdown started.
const MAX_ROUNDS: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cleanup {
    Automatic,
    Collect,
    Shutdown,
}

impl Vm {
    pub(crate) fn collect_idle(&mut self) -> Result<(), RunError> {
        let result = self.with_entry(|vm| {
            vm.collect();
            vm.drain(Cleanup::Collect)
        });
        // Keep ordinary scratch space between calls. A single large argument
        // list should not pin a large register buffer after an explicit collection.
        if self.interpreter.stack.len() > 4096 {
            let shrunk = self
                .interpreter
                .shrink_stack()
                .map_err(|error| self.run_error(error));
            return result.and(shrunk);
        }
        result
    }

    pub(crate) fn close(&mut self) -> Result<(), RunError> {
        self.with_entry(|vm| vm.drain(Cleanup::Shutdown))
    }

    pub(super) fn drain_finalizers(&mut self) -> Result<(), RunError> {
        self.drain(Cleanup::Automatic)
    }

    fn drain(&mut self, mode: Cleanup) -> Result<(), RunError> {
        if self.interpreter.draining
            || (mode == Cleanup::Automatic && self.heap.pending_finalizers() == 0)
        {
            return Ok(());
        }
        // Keep the entire batch rooted until a close can enter the VM.
        // Normal run completion drains any owners still waiting.
        if mode == Cleanup::Automatic && self.interpreter.depth() >= self.recursion_limit() {
            return Ok(());
        }
        self.interpreter.draining = true;
        // Keep both charged buffers. A nested close needs a separate exception stack.
        std::mem::swap(
            &mut self.interpreter.interrupted,
            &mut self.interpreter.handled,
        );
        let result = self.drain_rounds(mode);
        self.interpreter.handled.clear();
        std::mem::swap(
            &mut self.interpreter.interrupted,
            &mut self.interpreter.handled,
        );
        self.interpreter.draining = false;
        // Native loops observe a stop without consuming it. This may be
        // the last drain of a run, with no later dispatch to clear it.
        if self.poll_stop() || matches!(result, Err(RunError::Stopped)) {
            self.abandon_after_stop();
            return Err(RunError::Stopped);
        }
        result
    }

    fn drain_rounds(&mut self, mode: Cleanup) -> Result<(), RunError> {
        let mut first = Ok(());
        for round in 0..=MAX_ROUNDS {
            if self.poll_stop() {
                return Err(RunError::Stopped);
            }
            if mode == Cleanup::Shutdown {
                self.heap.queue_shutdown();
            }
            let count = self.heap.pending_finalizers();
            if count == 0 {
                break;
            }
            if round == MAX_ROUNDS {
                if mode != Cleanup::Automatic {
                    let failure =
                        Raised::new(ErrorKind::RuntimeError, "generator cleanup did not finish");
                    first?;
                    return Err(self.run_error(failure));
                }
                self.interrupt().request_collection();
                break;
            }
            self.heap.order_finalizers();
            for index in (0..count).rev() {
                if self.poll_stop() {
                    return Err(RunError::Stopped);
                }
                let Some(owner) = self.heap.take_finalizer(index) else {
                    break;
                };
                self.charge_step().map_err(|_| RunError::Stopped)?;
                let result = self.with_roots(&[owner], |vm| vm.resume(owner, ResumeInput::Close));
                if let Err(failure) = result {
                    // A failed reservation can prevent close from entering
                    // the saved frame. Keep the owner rooted for a later drain.
                    if self.interrupt().memory_denied() {
                        if self
                            .heap
                            .get::<Generator>(owner)
                            .is_some_and(|g| g.state == GeneratorState::Suspended)
                        {
                            self.heap.retry_finalizer(owner);
                        }
                        return Err(RunError::Stopped);
                    }
                    // The Rust stack guard can also reject entry before
                    // the saved frame moves. Retry after the caller returns.
                    if mode == Cleanup::Automatic
                        && self.interpreter.depth() > 0
                        && self.is_error(&failure, ErrorKind::RecursionError)
                        && self
                            .heap
                            .get::<Generator>(owner)
                            .is_some_and(|g| g.state == GeneratorState::Suspended)
                    {
                        self.heap.retry_finalizer(owner);
                        return Ok(());
                    }
                    let error = self.run_error(failure);
                    if matches!(error, RunError::Stopped) {
                        return Err(error);
                    }
                    if mode != Cleanup::Automatic && first.is_ok() {
                        first = Err(error);
                    } else {
                        let _ = writeln!(
                            io::stderr(),
                            "Exception ignored while closing generator: {error}"
                        );
                    }
                }
            }
        }
        first
    }
}
