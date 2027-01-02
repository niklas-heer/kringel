//! Host modules own their entries until the receiving engine converts them.

use kringel_bytecode::VerifiedProgram;

use crate::convert::{self, ConvertError};
use crate::types::{dict, module};
use crate::value::Value;
use crate::{ConfiguredEngine, ErrorKind, Handle, HostError, IntoPython, RunError, Vm};

type Make = Box<dyn FnOnce(&mut Vm, &str, &str) -> Result<Value, ConvertError> + Send>;

/// A module to register in one engine. Dotted names require a registered parent.
pub struct Module {
    name: String,
    entries: Vec<(String, Make)>,
}

impl Module {
    /// Creates an empty module. The engine checks its name at registration.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            entries: Vec::new(),
        }
    }

    /// Adds an owned value for conversion when the module is registered.
    /// Use a string literal or an owned `String` for text.
    ///
    /// # Errors
    ///
    /// Rejects empty names, duplicates and reserved module metadata.
    pub fn value(
        &mut self,
        name: &str,
        value: impl IntoPython + Send + 'static,
    ) -> Result<(), HostError> {
        self.add(name, move |vm, _, _| convert::encode(vm, value))
    }

    pub(crate) fn add(
        &mut self,
        name: &str,
        make: impl FnOnce(&mut Vm, &str, &str) -> Result<Value, ConvertError> + Send + 'static,
    ) -> Result<(), HostError> {
        if name.is_empty() || module::reserved(name) {
            return Err(HostError::Registration(format!(
                "invalid module member {name:?}"
            )));
        }
        if self.entries.iter().any(|(member, _)| member == name) {
            return Err(HostError::Registration(format!(
                "duplicate module member {name:?}"
            )));
        }
        self.entries.push((name.to_owned(), Box::new(make)));
        Ok(())
    }

    fn prepare(self, vm: &mut Vm) -> Result<(module::Registration, Handle), ConvertError> {
        let target = vm.module_name(&self.name).map_err(|error| {
            ConvertError::Host(match vm.run_error(error) {
                RunError::Python(error)
                    if matches!(
                        error.kind,
                        Some(ErrorKind::ValueError | ErrorKind::ModuleNotFoundError)
                    ) =>
                {
                    HostError::Registration(error.message)
                }
                other => HostError::Run(other),
            })
        })?;
        let namespace = dict::try_new(vm)?;
        vm.with_registers(1, &[namespace], |vm, _| {
            for (name, make) in self.entries {
                vm.check_stop()?;
                let value = make(vm, &self.name, &name).map_err(|error| error.at(&name))?;
                // Plain string keys in a fresh dictionary cannot invoke Python.
                let key = vm.heap.alloc_str(&name)?;
                dict::insert(vm, namespace, key, value)?;
            }
            let pending = vm.prepare_module(&target, namespace)?;
            let interpreter = &mut vm.interpreter;
            let handle = interpreter
                .handles
                .insert(pending.module, &mut interpreter.memory)?;
            Ok((pending, handle))
        })
    }
}

impl<C> ConfiguredEngine<C> {
    /// Makes a module available to imports and returns a handle to it.
    /// The stack requirements of [`Engine::run`](crate::Engine::run) apply.
    ///
    /// # Errors
    ///
    /// Rejects empty name components, missing parents and duplicate modules.
    /// If registration fails, neither the module nor its parent binding changes.
    pub fn register(&mut self, module: Module) -> Result<Handle, HostError> {
        let (pending, handle) = self.0.with_entry(|vm| {
            module.prepare(vm).map_err(|error| match error {
                ConvertError::Host(error) => error,
                ConvertError::Raised(error) => HostError::Run(vm.run_error(error)),
            })
        })?;
        // The handle roots the new module. Publish only after the entry has
        // checked for stops and limits. Publication itself cannot run Python.
        pending
            .publish(&mut self.0)
            .map_err(|error| self.0.run_error(error))?;
        Ok(handle)
    }

    /// Executes the program in a registered module. Functions keep using that
    /// module's dictionary when called later, including from other modules.
    /// The stack requirements of [`Engine::run`](crate::Engine::run) apply.
    ///
    /// # Errors
    ///
    /// Rejects foreign handles and non-modules before linking. Returns execution
    /// errors as [`HostError::Run`].
    pub fn run_in(&mut self, module: &Handle, program: &VerifiedProgram) -> Result<(), HostError> {
        let value = self.0.interpreter.handles.resolve(module)?;
        if !self.0.is_registered_module(value) {
            return Err(HostError::Registration(
                "expected a registered module".into(),
            ));
        }
        self.0.run_in(value, program)?;
        Ok(())
    }
}

#[test]
fn a_stop_during_the_last_conversion_cancels_publication() {
    let mut engine = crate::Engine::builder().collect_always(true).build();
    let stop = engine.stop_handle();
    let mut child = Module::new("pkg.child");
    child
        .add("last", move |_, module, member| {
            assert_eq!((module, member), ("pkg.child", "last"));
            stop.stop();
            Ok(Value::NONE)
        })
        .unwrap();
    engine.register(Module::new("pkg")).unwrap();
    assert!(matches!(
        engine.register(child),
        Err(HostError::Run(RunError::Stopped))
    ));
    engine.collect().unwrap();
    let parent = engine.0.import_module("pkg").unwrap();
    let name = engine.0.intern("child").unwrap();
    assert_eq!(engine.0.find_attr(parent, name), Ok(None));
    engine.register(Module::new("pkg.child")).unwrap();
}
