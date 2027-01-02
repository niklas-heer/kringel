//! Calls from Rust. A nested call shares the outer entry and propagates
//! Python exceptions without formatting them.

use crate::convert::{self, Arguments, ConvertError, FromPython, IntoPython};
use crate::native::Keywords;
use crate::types::dict;
use crate::value::Value;
use crate::vm::Vm;
use crate::{ConfiguredEngine, Handle, HostError, RunError};

impl From<RunError> for HostError {
    fn from(error: RunError) -> Self {
        Self::Run(error)
    }
}

impl<C> ConfiguredEngine<C> {
    /// Calls a function in the main namespace. Pass a tuple of arguments, or
    /// `()` for no arguments. The return type selects the result conversion.
    /// The stack requirements of [`Self::run`] apply.
    ///
    /// # Errors
    ///
    /// Reports missing names, conversion failures, Python errors and stops.
    pub fn call<R: FromPython>(
        &mut self,
        name: &str,
        args: impl Arguments,
    ) -> Result<R, HostError> {
        self.call_kw(name, args, std::iter::empty::<(&str, ())>())
    }

    /// Calls a retained callable, even if its original name has changed.
    ///
    /// # Errors
    ///
    /// As for [`Self::call`]. Rejects handles from other engines.
    pub fn call_handle<R: FromPython>(
        &mut self,
        handle: &Handle,
        args: impl Arguments,
    ) -> Result<R, HostError> {
        self.call_handle_kw(handle, args, std::iter::empty::<(&str, ())>())
    }

    /// Like [`Self::call`], with keyword arguments in iteration order.
    ///
    /// # Errors
    ///
    /// As for [`Self::call`]. Rejects duplicate keyword names before dispatch.
    pub fn call_kw<'a, R: FromPython>(
        &mut self,
        name: &str,
        args: impl Arguments,
        keywords: impl IntoIterator<Item = (&'a str, impl IntoPython)>,
    ) -> Result<R, HostError> {
        self.0.with_entry(|vm| {
            let callee = vm.host_global(name)?;
            vm.host_call(callee, args, keywords)
        })
    }

    /// Like [`Self::call_handle`], with keyword arguments in iteration order.
    ///
    /// # Errors
    ///
    /// As for [`Self::call_kw`]. Rejects handles from other engines.
    pub fn call_handle_kw<'a, R: FromPython>(
        &mut self,
        handle: &Handle,
        args: impl Arguments,
        keywords: impl IntoIterator<Item = (&'a str, impl IntoPython)>,
    ) -> Result<R, HostError> {
        self.0.with_entry(|vm| {
            let callee = vm.interpreter.handles.resolve(handle)?;
            vm.host_call(callee, args, keywords)
        })
    }
}

impl Vm {
    fn host_call<'a, R: FromPython>(
        &mut self,
        callee: Value,
        args: impl Arguments,
        keywords: impl IntoIterator<Item = (&'a str, impl IntoPython)>,
    ) -> Result<R, HostError> {
        self.with_reserved_registers(1, &[], |vm, result_slot| {
            let result = vm.invoke(callee, args, keywords, result_slot);
            match result {
                Ok(value) => vm.finish(Ok(value)).map_err(HostError::Run),
                Err(ConvertError::Raised(error)) => vm.finish(Err(error)).map_err(HostError::Run),
                Err(ConvertError::Host(error)) => {
                    vm.finish(Ok(()))?;
                    Err(error)
                }
            }
        })
        .unwrap_or_else(|error| self.finish(Err(error)).map_err(HostError::Run))
    }

    /// The caller reserves a register for the result through conversion and cleanup.
    /// Keep indexes only. Any call into Python can move the register stack.
    pub(crate) fn invoke<'a, R: FromPython>(
        &mut self,
        callee: Value,
        args: impl Arguments,
        keywords: impl IntoIterator<Item = (&'a str, impl IntoPython)>,
        result_slot: usize,
    ) -> Result<R, ConvertError> {
        self.check_stop()?;
        self.with_registers(2, &[callee], |vm, start| {
            let positional = convert::arguments(vm, args)?;
            vm.with_registers(positional.len(), &positional, |vm, _| {
                let mut given = Keywords::None;
                for (name, input) in keywords {
                    vm.check_stop()?;
                    let table = if let Keywords::Dict(value) = given {
                        value
                    } else {
                        let value = dict::try_new(vm)?;
                        vm.interpreter.set_register(start.saturating_add(1), value);
                        given = Keywords::Dict(value);
                        value
                    };
                    let value = convert::encode(vm, input).map_err(|error| error.at(name))?;
                    // Neither allocating a plain string nor inserting the pair
                    // collects. The dictionary roots this value on the next turn.
                    let key = vm.heap.alloc_str(name)?;
                    if dict::insert(vm, table, key, value)?.is_some() {
                        return Err(ConvertError::Host(HostError::DuplicateKeyword(
                            name.to_owned(),
                        )));
                    }
                }
                vm.check_stop()?;
                let result = vm.call_values(callee, None, &positional, given)?;
                vm.interpreter.set_register(result_slot, result);
                convert::decode(vm, result)
            })
        })
    }
}
