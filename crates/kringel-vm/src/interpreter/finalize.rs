//! Collection only schedules cleanup. At a safe point the VM can call Python again.

use std::io::{self, Write};

use super::ResumeInput;
use crate::error::{ErrorKind, Raised, RunError};
use crate::heap::{Generator, GeneratorState};
use crate::vm::Vm;

// Cleanup may start more generators. Limit generations, not the number of
// owners already suspended when shutdown started.
const MAX_ROUNDS: usize = 16;

impl Vm {
    pub(crate) fn close(&mut self) -> Result<(), RunError> {
        self.reset();
        self.drain_finalizers(true)
    }

    pub(super) fn drain_finalizers(&mut self, shutdown: bool) -> Result<(), RunError> {
        if self.interpreter.draining || (!shutdown && self.heap.pending_finalizers() == 0) {
            return Ok(());
        }
        // Keep the entire batch rooted until a close can enter the VM.
        // Normal run completion drains any owners still waiting.
        if !shutdown && self.interpreter.depth() >= self.recursion_limit() {
            return Ok(());
        }
        self.interpreter.draining = true;
        self.interpreter.interrupted = std::mem::take(&mut self.interpreter.handled);
        let result = self.drain_rounds(shutdown);
        self.interpreter.handled = std::mem::take(&mut self.interpreter.interrupted);
        self.interpreter.draining = false;
        // Native loops observe a stop without consuming it. This may be
        // the last drain of a run, with no later dispatch to clear it.
        if self.take_stop_request() || matches!(result, Err(RunError::Stopped)) {
            self.heap.abandon_generators();
            return Err(RunError::Stopped);
        }
        result
    }

    fn drain_rounds(&mut self, shutdown: bool) -> Result<(), RunError> {
        let mut first = Ok(());
        for round in 0..=MAX_ROUNDS {
            if self.take_stop_request() {
                return Err(RunError::Stopped);
            }
            if shutdown {
                self.heap.queue_shutdown();
            }
            let count = self.heap.pending_finalizers();
            if count == 0 {
                break;
            }
            if round == MAX_ROUNDS {
                if shutdown {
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
                if self.take_stop_request() {
                    return Err(RunError::Stopped);
                }
                let Some(owner) = self.heap.take_finalizer(index) else {
                    break;
                };
                let result = self.with_roots(&[owner], |vm| vm.resume(owner, ResumeInput::Close));
                if let Err(failure) = result {
                    // The Rust stack guard can also reject entry before
                    // the saved frame moves. Retry after the caller returns.
                    if !shutdown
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
                    if shutdown && first.is_ok() {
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
