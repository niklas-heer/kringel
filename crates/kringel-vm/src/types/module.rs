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

/// Resolve an existing dictionary key before publishing a module or link.
/// Equality can run Python. No Python may run between lookup and store.
pub struct Binding {
    namespace: Value,
    key: Value,
    hash: i64,
    index: Option<usize>,
}

impl Binding {
    pub(crate) fn lookup(vm: &mut Vm, namespace: Value, key: Value) -> Result<Self, Raised> {
        let hash = vm.hash(key)?;
        let index = dict::find::<Dict>(vm, namespace, hash, key)?;
        Ok(Self {
            namespace,
            key,
            hash,
            index,
        })
    }

    pub(crate) fn store(self, vm: &mut Vm, value: Value) -> Result<(), Raised> {
        if let Some(index) = self.index {
            vm.object_mut::<Dict>(self.namespace)?
                .table
                .set(index, value);
            Ok(())
        } else {
            dict::insert_new::<Dict>(vm, self.namespace, self.hash, self.key, value)
        }
    }
}

/// A validated name and its parent dictionary and child key, if dotted.
/// Both the parent and the interned key stay rooted during member conversion.
pub struct ModuleName {
    symbol: Symbol,
    parent: Option<(Value, Value)>,
}

pub struct Registration {
    symbol: Symbol,
    pub(crate) module: Value,
    parent: Option<Binding>,
}

impl Registration {
    pub(crate) fn publish(self, vm: &mut Vm) -> Result<Value, Raised> {
        vm.modules.set(self.symbol, self.module)?;
        if let Some(parent) = self.parent
            && let Err(error) = parent.store(vm, self.module)
        {
            vm.modules.remove(self.symbol);
            return Err(error);
        }
        Ok(self.module)
    }
}

impl Vm {
    #[cfg(test)]
    pub fn register_module(&mut self, name: &str, namespace: Value) -> Result<Value, Raised> {
        let name = self.module_name(name)?;
        self.prepare_module(&name, namespace)?.publish(self)
    }

    /// Register parents before children. Each absolute name has one object per engine.
    pub(crate) fn module_name(&mut self, name: &str) -> Result<ModuleName, Raised> {
        if name.split('.').any(str::is_empty) {
            return Err(Raised::value_error("expected an absolute module name"));
        }
        let symbol = self.intern(name)?;
        if self.modules.get(symbol).is_some() {
            return Err(Raised::value_error(format!(
                "module '{name}' is already registered"
            )));
        }
        let parent = if let Some((package, child)) = name.rsplit_once('.') {
            let parent = self.import_module(package)?;
            if reserved(child) {
                return Err(Raised::value_error(format!(
                    "reserved module attribute '{child}'"
                )));
            }
            let namespace = self.object::<Module>(parent)?.namespace;
            let key = self.intern(child)?;
            Some((namespace, self.symbol_value(key)?))
        } else {
            None
        };
        Ok(ModuleName { symbol, parent })
    }

    pub(crate) fn prepare_module(
        &mut self,
        target: &ModuleName,
        namespace: Value,
    ) -> Result<Registration, Raised> {
        if self.heap.get::<Dict>(namespace).is_none() {
            return Err(Raised::type_error(
                "a module namespace must be a dictionary",
            ));
        }
        let name = self.symbol_value(target.symbol)?;
        let key = self.intern("__name__")?;
        dict::insert(self, namespace, self.symbol_value(key)?, name)?;
        let parent = target
            .parent
            .map(|(dict, key)| Binding::lookup(self, dict, key))
            .transpose()?;
        let module = self.heap.try_alloc(Module { name, namespace })?;
        Ok(Registration {
            symbol: target.symbol,
            module,
            parent,
        })
    }

    pub fn import_module(&mut self, name: &str) -> Result<Value, Raised> {
        let symbol = self.intern(name)?;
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

    /// Linked code relies on the registry keeping this object alive.
    pub(crate) fn is_registered_module(&self, value: Value) -> bool {
        self.heap
            .get::<Module>(value)
            .and_then(|module| self.heap.str(module.name))
            .and_then(|name| self.registered(name.as_str()))
            == Some(value)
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

pub fn reserved(name: &str) -> bool {
    matches!(
        name,
        "__name__"
            | "__dict__"
            | "__doc__"
            | "__package__"
            | "__loader__"
            | "__spec__"
            | "__builtins__"
            | "__class__"
            | "__file__"
            | "__cached__"
            | "__path__"
            | "__annotations__"
    )
}

#[test]
fn table_budget_failed_publication_leaves_registry_and_parent_ready_for_retry() {
    use crate::{Engine, Limit, RunError};

    const LIMIT: usize = usize::MAX - 1;
    let mut vm = Vm::try_new(Engine::builder().options, LIMIT).unwrap();
    let namespace = dict::try_new(&vm).unwrap();
    let parent = vm.module_name("pkg").unwrap();
    let pending = vm.prepare_module(&parent, namespace).unwrap();
    let held = LIMIT.strict_sub(vm.interrupt().retained());
    vm.interrupt().charge_memory(held).unwrap();
    let error = pending.publish(&mut vm).unwrap_err();
    assert_eq!(vm.run_error(error), RunError::Limit(Limit::Memory));
    assert_eq!(vm.registered("pkg"), None);
    vm.interrupt().release_memory(held);
    vm.register_module("pkg", namespace).unwrap();

    // Fill the parent's four entries, including __name__. The registry
    // has room for the child, but the parent's dictionary must grow.
    for key in 0..3 {
        dict::insert(&mut vm, namespace, Value::from_i32(key), Value::NONE).unwrap();
    }
    let child = vm.module_name("pkg.child").unwrap();
    let child_namespace = dict::try_new(&vm).unwrap();
    let pending = vm.prepare_module(&child, child_namespace).unwrap();
    let before = vm.interrupt().retained();
    let held = LIMIT.strict_sub(before);
    vm.interrupt().charge_memory(held).unwrap();
    let error = pending.publish(&mut vm).unwrap_err();
    assert_eq!(vm.run_error(error), RunError::Limit(Limit::Memory));
    assert!(vm.check_stop().is_ok());
    assert_eq!(vm.registered("pkg.child"), None);
    vm.interrupt().release_memory(held);
    assert_eq!(vm.interrupt().retained(), before);
    let key = vm.symbol_value(vm.find_symbol("child").unwrap()).unwrap();
    assert_eq!(dict::get(&mut vm, namespace, key), Ok(None));
    let value = vm.register_module("pkg.child", child_namespace).unwrap();
    assert_eq!(vm.registered("pkg.child"), Some(value));
    assert_eq!(dict::get(&mut vm, namespace, key), Ok(Some(value)));
}
