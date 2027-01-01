//! Context managers use descriptors on the type, even if the instance
//! shadows the method or overrides attribute lookup.

use super::items::check_set;
use crate::error::Raised;
use crate::heap::ExceptionObject;
use crate::types::Special;
use crate::value::Value;
use crate::vm::Vm;

impl Vm {
    pub(super) fn bind_context_method(
        &mut self,
        manager: Value,
        mode: u16,
    ) -> Result<Value, Raised> {
        check_set(manager)?;
        let method = match mode {
            0 => Special::Enter,
            1 => Special::Exit,
            _ => return Err(Raised::type_error("invalid context manager method")),
        };
        let owner = self.type_of(manager);
        let entry = self.special_value_of(owner, method)?;
        if entry == Value::UNSET {
            let detail = if method == Special::Exit {
                " (missed __exit__ method)"
            } else {
                ""
            };
            return Err(Raised::type_error(format!(
                "'{}' object does not support the context manager protocol{detail}",
                self.type_name(manager)
            )));
        }
        self.bind(entry, manager, owner)
    }

    pub(super) fn exception_info(&self, error: Value) -> Result<[Value; 3], Raised> {
        check_set(error)?;
        let exception = self
            .heap
            .get::<ExceptionObject>(error)
            .ok_or_else(|| Raised::type_error("expected an exception"))?;
        Ok([
            self.type_value(self.type_of(error)),
            error,
            exception.traceback,
        ])
    }
}
