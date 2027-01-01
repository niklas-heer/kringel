//! Only the host can register modules. Imports never search the filesystem.

use super::shape::Symbol;
use super::{PropertySpec, TypeSpec, dict};
use crate::error::{ErrorKind, Raised};
use crate::heap::{Dict, Module, TypeId};
use crate::value::Value;
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    properties: &[PropertySpec::member("__dict__", |vm, args| {
        Ok(vm.object::<Module>(args.receiver(vm))?.namespace)
    })],
    missing: "__annotations__",
    ..TypeSpec::built_in(TypeId::MODULE)
};

impl Vm {
    /// Register parents before children. Each absolute name has one object per engine.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the host builder follows in step 4")
    )]
    pub fn register_module(&mut self, name: &str, namespace: Value) -> Result<Value, Raised> {
        if self.heap.get::<Dict>(namespace).is_none() {
            return Err(Raised::type_error(
                "a module namespace must be a dictionary",
            ));
        }
        if name.split('.').any(str::is_empty) {
            return Err(Raised::value_error("expected an absolute module name"));
        }
        let symbol = self.intern(name);
        if self.modules.get(symbol).is_some() {
            return Err(Raised::value_error(format!(
                "module '{name}' is already registered"
            )));
        }
        let parent = if let Some((package, child)) = name.rsplit_once('.') {
            let parent = self.import_module(package)?;
            Some((parent, self.intern(child)))
        } else {
            None
        };
        let name = self.symbol_value(symbol);
        let key = self.intern("__name__");
        let key = self.symbol_value(key);
        dict::insert(self, namespace, key, name)?;
        let module = self.heap.alloc(Module { name, namespace });
        self.modules.set(symbol, module)?;
        if let Some((parent, child)) = parent
            && let Err(error) = self.set_attr(parent, child, module)
        {
            self.modules.remove(symbol);
            return Err(error);
        }
        Ok(module)
    }

    pub fn import_module(&mut self, name: &str) -> Result<Value, Raised> {
        let symbol = self.intern(name);
        self.import_symbol(symbol)
    }

    pub fn import_symbol(&self, symbol: Symbol) -> Result<Value, Raised> {
        if let Some(module) = self.modules.get(symbol) {
            return Ok(module);
        }
        let name = self.symbol_name(symbol);
        // Report the first missing package, as in "import missing.child".
        let missing = name
            .match_indices('.')
            .filter_map(|(end, _)| name.get(..end))
            .find(|prefix| self.registered(prefix).is_none())
            .unwrap_or(name);
        let message = self
            .heap
            .alloc_str(&format!("No module named '{missing}'"))?;
        let missing = self.heap.alloc_str(missing)?;
        Err(
            self.structured_error(ErrorKind::ModuleNotFoundError, &[message], |exc| {
                exc.name = missing;
                exc.value = message;
            }),
        )
    }

    fn registered(&self, name: &str) -> Option<Value> {
        self.modules.get(self.find_symbol(name)?)
    }

    pub fn import_from(&mut self, module: Value, member: Value) -> Result<Value, Raised> {
        let Some(&Module { name, .. }) = self.heap.get::<Module>(module) else {
            return Err(Raised::type_error("expected a module for import"));
        };
        if self.heap.str(member).is_none() {
            return Err(Raised::type_error(
                "expected a string for the imported name",
            ));
        }
        if let Some(value) = self.find_attr_value(module, member)? {
            return Ok(value);
        }
        let package = self.heap.str(name).ok_or_else(Raised::unset)?.as_str();
        let text = self.heap.str(member).ok_or_else(Raised::unset)?.as_str();
        if let Some(child) = self.registered(&format!("{package}.{text}")) {
            return Ok(child);
        }
        let message = self.heap.alloc_str(&format!(
            "cannot import name '{text}' from '{package}' (unknown location)"
        ))?;
        Err(
            self.structured_error(ErrorKind::ImportError, &[message], |exc| {
                exc.name = name;
                exc.name_from = member;
                exc.value = message;
            }),
        )
    }
}
