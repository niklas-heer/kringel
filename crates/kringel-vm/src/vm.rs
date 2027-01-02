//! The engine as built-in code sees it.
//!
//! `protocol.rs` has the operations of Python, such as `len` and `==`. This file has
//! what is not part of Python: calls, memory and names.
//!
//! # Values in Rust variables
//!
//! A collection frees every object that it cannot find, and it does not see the
//! variables of Rust code. It happens in only two places: in the main loop, while a Python
//! function runs, and in [`Vm::maybe_collect`]. But nearly everything can lead there, because
//! a class can have a Python function for every operation.
//!
//! These functions forbid collections while they run. So built-in code can hold any values
//! while it calls them:
//!
//! - [`Vm::call`], [`Vm::call_special`] and (in tests) `Vm::call_keywords`,
//! - the functions of `protocol.rs` with short names, such as [`Vm::len`] and [`Vm::equal`],
//! - [`Vm::get_attr`], [`Vm::find_attr`], [`Vm::set_attr`], [`Vm::delete_attr`],
//!   [`Vm::get_attr_value`], [`Vm::find_attr_value`], [`Vm::set_attr_value`],
//!   [`Vm::delete_attr_value`] and [`Vm::get_attr_str`].
//!
//! Every other function that runs code of a program, or that goes through many items, can
//! collect. Among them are [`Vm::fold`], `Vm::list_from`, `Vm::bind`, the functions in
//! `interpreter/call.rs`, and all whose name ends in `_in_registers` or starts with
//! `built_in_`. Each says so in its documentation, and also whether its caller must keep the
//! arguments alive. The collecting entry points begin with [`Vm::can_collect`] or
//! [`Vm::can_collect_but_keeps`], which collect on entry in debug tests with `collect_always`
//! and panic if a value in `needed` has no root. Because [`Vm::can_collect_but_keeps`] roots
//! its own arguments during that entry check, it does not catch a bug inside the function that
//! forgets to root them across a later collection. The check also runs only at function entry,
//! is skipped inside [`Vm::without_collection`], and only panics for `needed`, so an unrooted
//! caller local held across the call is swept instead of panicking and is caught by
//! `AddressSanitizer`. After a collecting function, use only the following values:
//!
//! - the arguments, read again with [`Args::get`](crate::native::Args::get),
//! - the values given to [`Vm::with_roots`], inside its body,
//! - the result of `fold`,
//! - and everything that one of these holds.

#[cfg(test)]
use std::alloc::{Layout, handle_alloc_error};
use std::cell::{Cell, OnceCell};
#[cfg(not(miri))]
use std::hint::black_box;
#[cfg(kringel_tail_calls)]
use std::io;
use std::io::Write;
use std::mem;
use std::ops::ControlFlow;
#[cfg(not(miri))]
use std::ptr;
use std::sync::Arc;

use num_bigint::BigInt;

use crate::error::{Limit, Raised, RunError};
use crate::heap::{Heap, HeapType, Interrupt, NativeFunction, NativeKind, TypeId};
use crate::interpreter::Interpreter;
use crate::native::{Keywords, NativeSpec};
use crate::table::Table;
use crate::types::shape::{Shapes, Symbol};
use crate::types::{NameTable, Special, TypeObject, TypeTable};
use crate::value::{MaybeValue, Value};

/// How much of the Rust stack nested calls can use, in bytes. The last call needs some room
/// after that, and so does the host before the first one. [`crate::Engine::run`] therefore asks
/// for a stack of 2 MB. Threads that Rust starts have that much, but others can have less.
pub const STACK_BUDGET: usize = 1 << 20;

/// Miri has no real stack addresses, so it counts the nested calls.
#[cfg(miri)]
const MAX_MIRI_DEPTH: usize = 50;

/// No object can be larger.
const MAX_OBJECT_BYTES: usize = 0xFFFF_FFFF;

/// The settings of an engine.
pub struct Options {
    pub output: Box<dyn Write + Send>,
    pub recursion_limit: usize,
    pub collect_always: bool,
}

/// What [`Vm::fold`] does with each item: it gets the state and the item.
///
/// It is a plain function, so it cannot hold other values that a collection would free.
pub type Step = fn(&mut Vm, Value, Value) -> Result<ControlFlow<Value, Value>, Raised>;

/// One engine.
pub struct Vm {
    pub heap: Heap,
    pub types: TypeTable,
    pub shapes: Shapes,
    pub interpreter: Interpreter,
    pub modules: NameTable,
    pub compiler: Option<crate::Compiler>,
    /// Only the outer host entry consumes a stop. A callback can reenter
    /// the interpreter and ignore its result.
    in_entry: bool,
    // Keep configuration private until native iterators are metered too.
    pub(crate) step_limit: Option<u64>,
    remaining_steps: Option<u64>,
    // Nested dispatch uses the existing non-catchable stop path. Only the
    // outer host entry translates the latched reason into a public error.
    exhausted: Option<Limit>,
    options: Options,
    pub(crate) interrupt: Arc<Interrupt>,
    symbols: Symbols,
    /// Collections are forbidden while this is not 0.
    no_collection: usize,
    /// A collection was requested while they were forbidden.
    collection_is_due: bool,
    pub(crate) stack_budget: usize,
    /// An address in the Rust stack near the start of the run.
    #[cfg(not(miri))]
    stack_start: usize,
    /// The number of running [`Vm::with_stack`].
    #[cfg(miri)]
    stack_depth: usize,
    /// The objects whose `repr` is running.
    active_reprs: Vec<Value>,
}

impl Vm {
    #[cfg(test)]
    pub fn new(options: Options) -> Self {
        Self::try_new(options, usize::MAX)
            .unwrap_or_else(|_| handle_alloc_error(Layout::new::<Self>()))
    }

    pub(crate) fn try_new(options: Options, limit: usize) -> Result<Self, RunError> {
        let interrupt = Arc::new(Interrupt::with_memory_limit(limit));
        // Include inline engine storage and the shared control block.
        interrupt
            .charge_memory(
                size_of::<Self>()
                    .saturating_add(size_of::<Interrupt>())
                    .saturating_add(size_of::<[usize; 2]>()),
            )
            .map_err(|_| RunError::Limit(Limit::Memory))?;
        if options.collect_always {
            interrupt.request_collection();
        }
        let mut memory = crate::memory::Memory::new(usize::MAX);
        memory
            .attach(&interrupt)
            .map_err(|_| RunError::Limit(Limit::Memory))?;
        let interpreter =
            Interpreter::try_new(memory).map_err(|_| RunError::Limit(Limit::Memory))?;
        let mut vm = Self {
            heap: Heap::new(Arc::clone(&interrupt)),
            types: TypeTable::new(&interrupt).map_err(|_| RunError::Limit(Limit::Memory))?,
            shapes: Shapes::new(),
            interpreter,
            modules: NameTable::tracked(&interrupt),
            compiler: None,
            in_entry: false,
            step_limit: None,
            remaining_steps: None,
            exhausted: None,
            options,
            interrupt,
            symbols: Symbols::new(),
            no_collection: 0,
            collection_is_due: false,
            #[cfg(not(miri))]
            stack_start: stack_address(),
            #[cfg(miri)]
            stack_depth: 0,
            active_reprs: Vec::new(),
            stack_budget: STACK_BUDGET,
        };
        vm.set_up().map_err(|_| RunError::Limit(Limit::Memory))?;
        Ok(vm)
    }

    /// Creates an engine without built-in types or functions for the startup tail-call check.
    #[cfg(kringel_tail_calls)]
    pub fn new_bare() -> Self {
        let interrupt = Arc::new(Interrupt::new());
        Self {
            heap: Heap::new(Arc::clone(&interrupt)),
            types: TypeTable::empty(),
            shapes: Shapes::new(),
            interpreter: Interpreter::new(),
            modules: NameTable::new(),
            compiler: None,
            in_entry: false,
            step_limit: None,
            remaining_steps: None,
            exhausted: None,
            options: Options {
                output: Box::new(io::sink()),
                recursion_limit: 16,
                collect_always: false,
            },
            interrupt,
            symbols: Symbols::new(),
            no_collection: 0,
            collection_is_due: false,
            stack_start: stack_address(),
            active_reprs: Vec::new(),
            stack_budget: STACK_BUDGET,
        }
    }

    fn set_up(&mut self) -> Result<(), Raised> {
        self.set_up_types()?;
        self.set_up_built_ins()?;
        let main = self.heap.alloc_str_ascii("__main__")?;
        let name = self.intern("__name__")?;
        self.interpreter.set_main_name(name, main)
    }

    /// Adds a function to the built-in names.
    pub fn add_function(&mut self, spec: &'static NativeSpec) -> Result<(), Raised> {
        let function = self.heap.try_alloc(NativeFunction {
            function: spec,
            kind: NativeKind::Function,
        })?;
        let name = self.intern(spec.name)?;
        self.interpreter.set_built_in(name, function)
    }

    /// Starts a host operation on an idle VM. Calls made from Python share
    /// this entry, including the Rust stack origin and any pending stop.
    pub fn with_entry<T, E: From<RunError>>(
        &mut self,
        body: impl FnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<T, E> {
        self.reset();
        if self.take_stop_request() {
            self.heap.abandon_generators();
            return Err(RunError::Stopped.into());
        }
        self.in_entry = true;
        self.remaining_steps = self.step_limit;
        let result = body(self);
        self.in_entry = false;
        let denied = self.interrupt.take_memory_denial();
        if denied {
            // Close only frames already executing. A generator waiting for
            // room to resume still owns its registers and handlers.
            self.abandon_to(0);
        }
        self.interpreter.reset();
        self.remaining_steps = None;
        let stopped = self.take_stop_request();
        if denied {
            return Err(RunError::Limit(Limit::Memory).into());
        }
        if let Some(limit) = self.exhausted.take() {
            if limit == Limit::Steps {
                self.heap.abandon_generators();
            }
            return Err(RunError::Limit(limit).into());
        }
        if stopped {
            self.heap.abandon_generators();
            // An exception already in flight takes precedence.
            return result.and(Err(RunError::Stopped.into()));
        }
        result
    }

    #[cfg(kringel_tail_calls)]
    pub(crate) const fn has_step_budget(&self) -> bool {
        self.remaining_steps.is_some()
    }

    /// One charge per operation, before it can have any side effects.
    #[inline]
    pub(crate) fn charge_step(&mut self) -> Result<(), Raised> {
        if let Some(left) = &mut self.remaining_steps {
            let Some(next) = left.checked_sub(1) else {
                return Err(self.exhaust(Limit::Steps));
            };
            *left = next;
        }
        Ok(())
    }

    /// One charge for a batch without callbacks or visible intermediate results.
    pub(crate) fn charge_items(&mut self, count: usize) -> Result<(), Raised> {
        if let Some(left) = &mut self.remaining_steps {
            let Some(next) = u64::try_from(count).ok().and_then(|n| left.checked_sub(n)) else {
                *left = 0;
                return Err(self.exhaust(Limit::Steps));
            };
            *left = next;
        }
        Ok(())
    }

    #[cold]
    pub(crate) fn exhaust(&mut self, limit: Limit) -> Raised {
        self.exhausted.get_or_insert(limit);
        self.interrupt.request_stop();
        Raised::Stopped
    }

    pub(crate) fn abandon_after_stop(&mut self) {
        if !self.interrupt.memory_denied() && self.exhausted != Some(Limit::Programs) {
            self.heap.abandon_generators();
        }
    }

    /// Consumes a failed reservation outside a Python entry, for example
    /// when a host asks for a handle. Leave concurrent stop requests intact.
    pub(crate) fn idle_memory_denial(&self) -> bool {
        !self.in_entry && self.interrupt.take_memory_denial()
    }

    /// Prepares for a new run. Something can be left over from the last one if the output
    /// panicked and the host continued.
    pub fn reset(&mut self) {
        if self.in_entry {
            // A host panic may have unwound past the normal exit.
            self.interrupt.take_memory_denial();
        }
        self.in_entry = false;
        self.remaining_steps = None;
        self.exhausted = None;
        self.abandon_to(0);
        self.interpreter.reset();
        self.symbols.clear_cache();
        self.no_collection = 0;
        if mem::take(&mut self.collection_is_due) {
            self.interrupt.request_collection();
        }
        self.active_reprs.clear();
        #[cfg(not(miri))]
        {
            self.stack_start = stack_address();
        }
        #[cfg(miri)]
        {
            self.stack_depth = 0;
        }
    }

    pub const fn interrupt(&self) -> &Arc<Interrupt> {
        &self.interrupt
    }

    /// How many functions can run at once.
    #[inline]
    pub const fn recursion_limit(&self) -> usize {
        self.options.recursion_limit
    }

    /// Where `print` writes to.
    pub fn output(&mut self) -> &mut dyn Write {
        &mut *self.options.output
    }
}

/// Calls.
impl Vm {
    /// Calls any value.
    pub fn call(&mut self, callee: Value, arguments: &[Value]) -> Result<Value, Raised> {
        self.without_collection(|vm| vm.call_values(callee, None, arguments, Keywords::None))
    }

    /// Like [`Vm::call`]. `keywords` is a dictionary whose keys are strings.
    #[cfg(test)]
    pub fn call_keywords(
        &mut self,
        callee: Value,
        arguments: &[Value],
        keywords: Value,
    ) -> Result<Value, Raised> {
        self.without_collection(|vm| {
            vm.call_values(callee, None, arguments, Keywords::Dict(keywords))
        })
    }

    /// Calls a special method of the type of `value`. Returns [`MaybeValue::NONE`] if the
    /// type does not have it.
    ///
    /// `arguments` are those after `self`. A class can set the method to `None` to say
    /// that it does not support the operation. The call then raises `TypeError`, as in
    /// `CPython`.
    pub fn call_special(
        &mut self,
        value: Value,
        method: Special,
        arguments: &[Value],
    ) -> Result<MaybeValue, Raised> {
        self.without_collection(|vm| vm.call_special_in_registers(value, method, arguments))
    }

    /// Like [`Vm::call_special`], but a collection can happen inside. This function keeps the
    /// arguments alive as long as it needs them.
    pub fn call_special_in_registers(
        &mut self,
        value: Value,
        method: Special,
        arguments: &[Value],
    ) -> Result<MaybeValue, Raised> {
        let owner = self.type_of(value);
        self.call_special_with_type(owner, value, method, arguments)
    }

    /// Like [`Vm::call_special_in_registers`], when the caller already computed `owner`.
    ///
    /// **A collection can happen inside**, with the same rule.
    #[inline]
    pub(crate) fn call_special_with_type(
        &mut self,
        owner: TypeId,
        value: Value,
        method: Special,
        arguments: &[Value],
    ) -> Result<MaybeValue, Raised> {
        let entry = match self.types.user_special(owner, method) {
            Some(entry) => entry,
            None => self.built_in_special_value(owner, method)?,
        };
        if entry == Value::UNSET {
            return Ok(MaybeValue::NONE);
        }
        self.call_special_entry(owner, value, entry, arguments)
            .map(MaybeValue::some)
    }

    /// Calls a special method entry that the caller has already looked up on `owner`.
    ///
    /// **A collection can happen inside**, with the rule of [`Vm::call_special_in_registers`].
    #[inline(never)]
    pub(crate) fn call_special_entry(
        &mut self,
        owner: TypeId,
        value: Value,
        entry: Value,
        arguments: &[Value],
    ) -> Result<Value, Raised> {
        #[cfg(debug_assertions)]
        if self.options.collect_always {
            let mut kept = Vec::with_capacity(arguments.len().saturating_add(2));
            kept.extend([entry, value]);
            kept.extend_from_slice(arguments);
            self.can_collect_but_keeps(&kept);
        }
        if self.takes_object(entry) {
            return self.call_special_method(entry, value, arguments);
        }
        // `__get__` can run any code, and the caller may have the arguments only in a Rust
        // variable.
        let bound = self.with_roots(arguments, |vm| vm.bind(entry, value, owner))?;
        self.call_values(bound, None, arguments, Keywords::None)
    }

    /// Goes through all items of an iterable, like `for item in iterable`.
    ///
    /// Each step gets the state and an item. It returns the next state, or
    /// `ControlFlow::Break` with a result to end early. Without a break, the last state is
    /// the result.
    ///
    /// **A collection can happen while it gets an item.** After `fold`, use only its result,
    /// the arguments and values from [`Vm::with_roots`]. The start of this file explains
    /// why.
    ///
    /// ```ignore
    /// // Right: the list is the state, so a collection keeps it.
    /// let list = vm.alloc_as(List::default(), TypeId::LIST);
    /// let list = vm.fold(iterable, list, append)?;
    ///
    /// // Wrong: nothing but this variable knows `first`. It can be freed during `fold`.
    /// let first = vm.str(number)?;
    /// let sum = vm.fold(iterable, zero, add)?;
    /// vm.binary(Operator::Add, first, sum)
    ///
    /// // Right: `with_roots` keeps `first` until its body ends.
    /// let first = vm.str(number)?;
    /// vm.with_roots(&[first], |vm| {
    ///     let sum = vm.fold(iterable, zero, add)?;
    ///     vm.binary(Operator::Add, first, sum)
    /// })
    /// ```
    pub fn fold(&mut self, iterable: Value, state: Value, step: Step) -> Result<Value, Raised> {
        self.can_collect_but_keeps(&[iterable, state]);
        self.with_registers(3, &[iterable, state], |vm, position| {
            let iterator = vm.iter_in_registers(iterable)?;
            vm.interpreter.set_register(position, iterator);
            let state = position.saturating_add(1);
            let item = position.saturating_add(2);
            loop {
                vm.check_stop()?;
                vm.maybe_collect();
                // A `filter` can run for long inside, so this allows collections too.
                let Some(next) = vm.next_in_registers(iterator)?.into_option() else {
                    return Ok(vm.interpreter.register(state));
                };
                vm.interpreter.set_register(item, next);
                let old = vm.interpreter.register(state);
                match vm.without_collection(|vm| step(vm, old, next))? {
                    ControlFlow::Continue(new) => vm.interpreter.set_register(state, new),
                    ControlFlow::Break(result) => return Ok(result),
                }
            }
        })
    }
}

/// Memory.
impl Vm {
    /// Keeps `values` alive while `body` runs, also during [`Vm::fold`] and
    /// [`Vm::maybe_collect`]. This ends with `body`, also after an error.
    pub fn with_roots<R>(
        &mut self,
        values: &[Value],
        body: impl FnOnce(&mut Self) -> Result<R, Raised>,
    ) -> Result<R, Raised> {
        self.with_registers(values.len(), values, |vm, _| body(vm))
    }

    /// Forbids collections while `body` runs, also after an error.
    #[inline]
    pub fn without_collection<R>(&mut self, body: impl FnOnce(&mut Self) -> R) -> R {
        self.no_collection = self.no_collection.saturating_add(1);
        let result = body(self);
        self.no_collection = self.no_collection.saturating_sub(1);
        if self.no_collection == 0 && self.collection_is_due {
            self.resume_collection();
        }
        result
    }

    #[cold]
    #[inline(never)]
    fn resume_collection(&mut self) {
        self.collection_is_due = false;
        self.interrupt.request_collection();
    }

    /// Frees unreachable objects if the heap has asked for it. Call it now and then in
    /// long loops that create objects.
    ///
    /// **Every value that is used afterwards must be a root.** The start of this file
    /// says which values are.
    ///
    /// ```ignore
    /// // Wrong: `key` is only in a Rust variable.
    /// let key = vm.call(function, &[item])?;
    /// vm.maybe_collect();
    /// keys.push(key);
    ///
    /// // Right: `keys` is a list that `with_roots` keeps, and `key` is in it.
    /// let key = vm.call(function, &[item])?;
    /// append(vm, keys, key)?;
    /// vm.maybe_collect();
    /// ```
    ///
    /// Does nothing inside a function that forbids collections.
    #[inline]
    pub fn maybe_collect(&mut self) {
        if self.interrupt.is_collection_requested() {
            self.collect_or_wait();
        }
    }

    /// Every function that can collect calls this or [`Vm::can_collect_but_keeps`] first, also
    /// if only a few values or classes lead to a collection. `needed` are the values that it
    /// uses after that, so **its caller must keep them alive**.
    ///
    /// This does something only in a debug build with `collect_always`: it collects, and it
    /// panics if a value in `needed` is no root. So a caller that forgets a root fails in every
    /// test that reaches it. Without this, it fails only if the test has a class that runs code
    /// at this place and a value that nothing else holds.
    #[inline]
    pub fn can_collect(&mut self, needed: &[Value]) {
        if cfg!(debug_assertions) && self.options.collect_always {
            self.collect_for_tests(needed, &[]);
        }
    }

    /// Like [`Vm::can_collect`], for a function that keeps its values alive itself as long as it
    /// needs them. Its caller can have them in Rust variables only, but must not use them
    /// afterwards.
    #[inline]
    pub fn can_collect_but_keeps(&mut self, kept: &[Value]) {
        if cfg!(debug_assertions) && self.options.collect_always {
            self.collect_for_tests(&[], kept);
        }
    }

    /// Both of these, for a function that keeps only some of its values alive.
    #[inline]
    pub fn can_collect_with(&mut self, needed: &[Value], kept: &[Value]) {
        if cfg!(debug_assertions) && self.options.collect_always {
            self.collect_for_tests(needed, kept);
        }
    }

    /// Like [`Vm::can_collect_but_keeps`] for `callee`. The names or the dictionary of
    /// `keywords` must be alive.
    #[inline]
    pub fn can_collect_in_call(&mut self, callee: Value, keywords: Keywords) {
        if cfg!(debug_assertions) && self.options.collect_always {
            match keywords {
                Keywords::None => self.collect_for_tests(&[], &[callee]),
                Keywords::Dict(value) | Keywords::Named { names: value, .. } => {
                    self.collect_for_tests(&[value], &[callee]);
                }
            }
        }
    }

    #[cold]
    fn collect_for_tests(&mut self, needed: &[Value], kept: &[Value]) {
        if self.no_collection == 0 {
            self.collect_and_check(needed, kept);
            self.interrupt.request_collection();
        }
    }

    #[cold]
    fn collect_or_wait(&mut self) {
        if self.no_collection > 0 {
            // The main loop would check the request again after every step.
            self.interrupt.clear_collection();
            self.collection_is_due = true;
            return;
        }
        self.collect();
        if self.options.collect_always {
            self.interrupt.request_collection();
        }
    }

    /// The heap, the interpreter with its roots, and every root outside of it.
    pub fn heap_and_roots(&mut self) -> (&mut Heap, &mut Interpreter, impl Iterator<Item = Value>) {
        // Clear the non-root lookup cache before a collection can free and reuse addresses.
        self.symbols.clear_cache();
        let names = self.symbols.values();
        let others = names
            .chain(self.types.values())
            .chain(self.modules.iter().map(|(_, module)| module))
            .chain(self.active_reprs.iter().copied());
        (&mut self.heap, &mut self.interpreter, others)
    }

    /// Raises `MemoryError` if one object would need more than 4 GiB. Ask before you
    /// create a large one.
    pub fn reserve(&self, bytes: usize) -> Result<(), Raised> {
        if bytes > MAX_OBJECT_BYTES {
            return Err(Raised::memory_error());
        }
        self.interrupt.check_memory(bytes)
    }

    /// Creates an object with an exact built-in type or with a subclass of it.
    ///
    /// Integers, floats and strings have functions of their own for this:
    /// [`Vm::try_int`], `Value::float` and [`Vm::alloc_str_as`].
    pub fn try_alloc_as<T: HeapType>(&self, object: T, id: TypeId) -> Result<Value, Raised> {
        let class = self.type_object(id);
        // The caches of the main loop rely on this, see `heap/cached.rs`.
        debug_assert!(
            (class.layout == TypeId::OBJECT) == (T::TYPE == TypeId::OBJECT),
            "a class has either only plain instances or none"
        );
        match class.root_shape {
            None => self.heap.try_alloc_with_type(object, id),
            Some(root_shape) => self.heap.try_alloc_subclass(object, id, root_shape),
        }
    }

    /// Like [`Vm::try_alloc_as`], for `str` and its subclasses.
    pub fn alloc_str_as(&self, text: &str, id: TypeId) -> Result<Value, Raised> {
        if let Some(root_shape) = self.type_object(id).root_shape {
            return self.heap.alloc_str_subclass(text, id, root_shape);
        }
        self.heap.alloc_str(text)
    }

    /// The items of a tuple, also of a subclass.
    #[inline]
    pub fn tuple(&self, value: Value) -> Option<&[Value]> {
        self.heap.tuple(value)
    }

    /// The object behind a value whose type the caller has checked. `self` of a built-in
    /// method is always such a value.
    #[inline]
    pub fn object<T: HeapType>(&self, value: Value) -> Result<&T, Raised> {
        self.heap.get(value).ok_or_else(wrong_object)
    }

    /// Like [`Vm::object`], to change it. If the object can gain memory by that, use
    /// [`Vm::change`].
    #[inline]
    pub fn object_mut<T: HeapType>(&mut self, value: Value) -> Result<&mut T, Raised> {
        self.heap.get_mut(value).ok_or_else(wrong_object)
    }

    /// Changes an object with a Rust type. If it gains memory, this tells the heap.
    ///
    /// ```ignore
    /// vm.change(list, |list: &mut List| list.items.push(item))?;
    /// ```
    ///
    /// `body` cannot use the engine. Prepare everything that it needs before.
    pub fn change<T: HeapType, R>(
        &mut self,
        value: Value,
        body: impl FnOnce(&mut T) -> R,
    ) -> Result<R, Raised> {
        let object = self.object_mut::<T>(value)?;
        let before = object.owned_bytes();
        let result = body(object);
        let grown = object.owned_bytes().saturating_sub(before);
        if grown > 0 {
            self.heap.grew(grown);
        }
        Ok(result)
    }

    /// The table reserves space against the engine limit before mutation.
    /// Separately report growth to the collector, just as in [`Self::change`].
    pub(crate) fn change_table<T: crate::types::dict::Hashed, R>(
        &mut self,
        owner: Value,
        change: impl FnOnce(&mut Table<T::Item>, &Interrupt) -> R,
    ) -> Result<R, Raised> {
        let table = self
            .heap
            .get_mut::<T>(owner)
            .ok_or_else(wrong_object)?
            .table_mut();
        let before = table.owned_bytes();
        let result = change(table, &self.interrupt);
        let grown = table.owned_bytes().saturating_sub(before);
        if grown > 0 {
            self.heap.grew(grown);
        }
        Ok(result)
    }

    /// Creates an exact `int`.
    #[inline]
    pub fn try_int(
        &self,
        number: impl TryInto<i64> + Into<BigInt> + Copy,
    ) -> Result<Value, Raised> {
        if let Some(small) = number.try_into().ok().and_then(Value::small_int) {
            return Ok(small);
        }
        self.alloc_int_slow(number)
    }

    #[cold]
    #[inline(never)]
    fn alloc_int_slow<T: Into<BigInt>>(&self, number: T) -> Result<Value, Raised> {
        self.heap.try_alloc::<BigInt>(number.into())
    }

    /// Creates an exact `int` from the result of a calculation.
    pub fn try_big_int(&self, number: BigInt) -> Result<Value, Raised> {
        let small = i64::try_from(&number).ok().and_then(Value::small_int);
        small.map_or_else(|| self.alloc_int_slow(number), Ok)
    }
}

/// Limits.
impl Vm {
    /// Runs `body`, or raises `RecursionError` if the Rust stack is nearly used up. Every
    /// function that can call itself through other objects needs this.
    ///
    /// Also notices a request to stop, because such functions can take very long.
    #[inline]
    pub fn with_stack<R>(
        &mut self,
        body: impl FnOnce(&mut Self) -> Result<R, Raised>,
    ) -> Result<R, Raised> {
        self.with_stack_in("", body)
    }

    /// Like [`Vm::with_stack`], with an ending for the `RecursionError` message such as
    /// `" in comparison"`.
    #[inline]
    pub fn with_stack_in<R>(
        &mut self,
        context: &'static str,
        body: impl FnOnce(&mut Self) -> Result<R, Raised>,
    ) -> Result<R, Raised> {
        self.check_stop()?;
        #[cfg(miri)]
        {
            if self.stack_budget == 0 || self.stack_depth >= MAX_MIRI_DEPTH {
                return Err(Raised::recursion_error_in(context));
            }
            self.stack_depth = self.stack_depth.saturating_add(1);
            let result = body(self);
            self.stack_depth = self.stack_depth.saturating_sub(1);
            result
        }
        #[cfg(not(miri))]
        {
            if self.stack_start.abs_diff(stack_address()) >= self.stack_budget {
                return Err(Raised::recursion_error_in(context));
            }
            body(self)
        }
    }

    /// Raises [`Raised::Stopped`] after a request to stop. Call it now and then in long
    /// loops.
    #[inline]
    pub fn check_stop(&self) -> Result<(), Raised> {
        if self.interrupt.is_stop_requested() {
            return Err(Raised::Stopped);
        }
        Ok(())
    }

    /// Leave the request visible to all nested calls until the host receives
    /// the result. A standalone dispatch without a host entry is resumable.
    pub fn poll_stop(&self) -> bool {
        if self.in_entry {
            self.interrupt.is_stop_requested()
        } else {
            self.take_stop_request()
        }
    }

    /// Uses up a request to stop, and returns whether there was one.
    pub fn take_stop_request(&self) -> bool {
        let requested = self.interrupt.is_stop_requested();
        if requested {
            self.interrupt.clear_stop();
        }
        requested
    }

    /// Notes that the `repr` of an object starts. Returns `false` if it is running
    /// already, because the object contains itself. The result is then `[...]` or similar.
    ///
    /// After `true`, call [`Vm::leave_repr`] in every case, also after an error.
    pub fn enter_repr(&mut self, value: Value) -> Result<bool, Raised> {
        if self.active_reprs.contains(&value) {
            return Ok(false);
        }
        self.interrupt.reserve_storage(&mut self.active_reprs, 1)?;
        self.active_reprs.push(value);
        Ok(true)
    }

    pub fn leave_repr(&mut self, value: Value) {
        if let Some(index) = self
            .active_reprs
            .iter()
            .rposition(|&active| active == value)
        {
            self.active_reprs.remove(index);
        }
    }
}

/// Names.
impl Vm {
    /// Returns the symbol of a name. The engine keeps every name until it is dropped.
    pub fn intern(&mut self, name: &str) -> Result<Symbol, Raised> {
        if let Some(special) = Special::find(name) {
            return Ok(special.symbol());
        }
        let hash = hash_name(name);
        if let Some(symbol) = self.find_dynamic_symbol_with_hash(name, hash) {
            return Ok(symbol);
        }
        let value = self.heap.alloc_str(name)?;
        self.symbols.add(&self.interrupt, hash, value)
    }

    /// Returns the symbol of a Python string, interning it without copying into a `String`.
    pub fn intern_value(&mut self, name: Value) -> Result<Symbol, Raised> {
        let text = self.heap.str(name).ok_or_else(wrong_object)?;
        let slice = text.as_str();
        if let Some(special) = Special::find(slice) {
            return Ok(special.symbol());
        }
        let hash = hash_name(slice);
        if let Some(symbol) = self.find_dynamic_symbol_with_hash(slice, hash) {
            return Ok(symbol);
        }
        // Reuse an exact `str` directly; copy a `str` subclass so `Symbols` never retains
        // a subclass instance or its attributes.
        let stored = if self.type_of(name) == TypeId::STR {
            name
        } else {
            self.heap.alloc_str(slice)?
        };
        self.symbols.add(&self.interrupt, hash, stored)
    }

    /// Returns the symbol of a name that is already interned. No object has an attribute
    /// with any other name.
    pub fn find_symbol(&self, name: &str) -> Option<Symbol> {
        if let Some(special) = Special::find(name) {
            return Some(special.symbol());
        }
        self.find_dynamic_symbol_with_hash(name, hash_name(name))
    }

    /// Looks up a non-special symbol by its text without checking [`Special::find`].
    #[inline]
    pub fn find_dynamic_symbol(&self, name: &str) -> Option<Symbol> {
        self.find_dynamic_symbol_with_hash(name, hash_name(name))
    }

    /// Returns the cached dynamic symbol for `name` if it was the last resolved dynamic name.
    #[inline]
    pub(crate) fn cached_dynamic_symbol(&self, name: Value) -> Option<Symbol> {
        self.symbols.cached_dynamic(name)
    }

    /// Remembers a validated non-hidden, non-dunder string value and its dynamic symbol.
    #[inline]
    pub(crate) fn remember_dynamic_symbol(&self, name: Value, symbol: Symbol) {
        self.symbols.remember_dynamic(name, symbol);
    }

    #[inline]
    fn find_dynamic_symbol_with_hash(&self, name: &str, hash: i64) -> Option<Symbol> {
        let bytes = name.as_bytes();
        let index = self.symbols.dynamic.find_by_hash(hash, |key| {
            self.heap
                .str_exact(key)
                .is_some_and(|text| name_eq(text.as_str().as_bytes(), bytes))
        })?;
        let number = index.checked_add(Special::COUNT)?;
        u32::try_from(number).ok().map(Symbol)
    }

    pub fn symbol_name(&self, name: Symbol) -> &str {
        if let Some(special) = Special::from_symbol(name) {
            return special.name();
        }
        let text = self
            .symbols
            .dynamic_value(name)
            .and_then(|value| self.heap.str(value));
        text.map_or("", |text| text.as_str())
    }

    /// The name as a Python string.
    pub fn symbol_value(&self, name: Symbol) -> Result<Value, Raised> {
        if let Some(special) = Special::from_symbol(name) {
            return self
                .symbols
                .special_value(special, &self.heap, self.interrupt());
        }
        self.symbols.dynamic_value(name).ok_or_else(Raised::unset)
    }
}

/// Types.
impl Vm {
    /// The exact type of a value.
    #[inline]
    pub fn type_of(&self, value: Value) -> TypeId {
        self.heap.type_of(value)
    }

    #[inline]
    pub fn type_object(&self, id: TypeId) -> &TypeObject {
        self.types.get(id)
    }

    /// Monotonic counter that changes when class mutations can invalidate attribute caches.
    #[inline]
    pub const fn class_epoch(&self) -> u64 {
        self.types.class_epoch()
    }

    pub fn type_name(&self, value: Value) -> &str {
        self.class_name(self.type_of(value))
    }

    /// Native type names in error messages include the module outside `builtins`.
    pub fn class_name(&self, id: TypeId) -> &str {
        match id {
            TypeId::UNION => "types.UnionType",
            TypeId::GENERIC_ALIAS => "types.GenericAlias",
            _ => &self.type_object(id).name,
        }
    }

    /// The name of the type in an error about an argument of a built-in function. Most of these
    /// errors in `CPython` say `None` and not `NoneType`.
    pub fn name_of_argument(&self, value: Value) -> &str {
        if value == Value::NONE {
            "None"
        } else {
            self.type_name(value)
        }
    }

    #[inline]
    pub fn is_instance(&self, value: Value, of: TypeId) -> bool {
        self.is_subclass(self.type_of(value), of)
    }

    #[inline]
    pub fn is_subclass(&self, id: TypeId, of: TypeId) -> bool {
        id == of || self.is_subclass_slow(id, of)
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn is_subclass_slow(&self, id: TypeId, of: TypeId) -> bool {
        self.type_object(id).mro.contains(&of)
    }

    /// The special method of the type of a value. It is [`Value::UNSET`] if the type does
    /// not have it, and [`Value::NONE`] if a class has switched it off.
    #[inline]
    pub fn special(&self, value: Value, method: Special) -> Value {
        self.types.special(self.type_of(value), method)
    }

    /// The special method of `id`, or [`Value::UNSET`].
    #[inline]
    pub fn special_of(&self, id: TypeId, method: Special) -> Value {
        self.types.special(id, method)
    }

    /// Whether the type of `value` defines or inherits `method` (even if set to `None`).
    #[inline]
    pub fn has_special(&self, value: Value, method: Special) -> bool {
        self.types.has_special(self.type_of(value), method)
    }

    /// Whether `id` defines or inherits `method` (even if set to `None`).
    #[inline]
    pub fn has_special_of(&self, id: TypeId, method: Special) -> bool {
        self.types.has_special(id, method)
    }
}

#[cold]
fn wrong_object() -> Raised {
    Raised::type_error("built-in code got an object of the wrong type")
}

/// Every name of an engine, in one table. The first [`Special::COUNT`] symbols are the
/// fixed names of [`Special::ALL`] and allocate their Python strings only on demand.
/// Dynamic names follow from `Special::COUNT` on; no entry is ever removed, so symbol
/// numbers never change.
struct Symbols {
    special_values: OnceCell<Vec<Cell<Value>>>,
    dynamic: Table<()>,
    /// Last validated dynamic (non-dunder, non-hidden) string value mapped to its symbol.
    /// Not a GC root; cleared before every collection so freed addresses cannot match.
    last_dynamic: Cell<(Value, Symbol)>,
}

impl Symbols {
    const fn new() -> Self {
        Self {
            special_values: OnceCell::new(),
            dynamic: Table::new(),
            last_dynamic: Cell::new((Value::UNSET, Symbol(0))),
        }
    }

    #[inline]
    fn clear_cache(&self) {
        self.last_dynamic.set((Value::UNSET, Symbol(0)));
    }

    #[inline]
    fn cached_dynamic(&self, name: Value) -> Option<Symbol> {
        let (cached, symbol) = self.last_dynamic.get();
        (cached == name && name != Value::UNSET).then_some(symbol)
    }

    #[inline]
    fn remember_dynamic(&self, name: Value, symbol: Symbol) {
        self.last_dynamic.set((name, symbol));
    }

    fn add(&mut self, account: &Interrupt, hash: i64, name: Value) -> Result<Symbol, Raised> {
        let symbol = self
            .dynamic
            .len()
            .checked_add(Special::COUNT)
            .and_then(|number| u32::try_from(number).ok())
            .ok_or_else(Raised::memory_error)?;
        self.dynamic.insert_in(account, hash, name, ())?;
        Ok(Symbol(symbol))
    }

    fn dynamic_value(&self, name: Symbol) -> Option<Value> {
        let index = usize::try_from(name.0).ok()?.checked_sub(Special::COUNT)?;
        self.dynamic.entry(index).map(|(_, value, ())| value)
    }

    #[inline(never)]
    fn special_value(
        &self,
        special: Special,
        heap: &Heap,
        account: &Interrupt,
    ) -> Result<Value, Raised> {
        let values = if let Some(values) = self.special_values.get() {
            values
        } else {
            // The cache lives as long as the engine, even if a string allocation fails.
            account.check_memory(size_of::<[Cell<Value>; Special::COUNT]>())?;
            let mut values = Vec::new();
            values
                .try_reserve_exact(Special::COUNT)
                .map_err(|_| Raised::memory_error())?;
            account.charge_memory(values.capacity().saturating_mul(size_of::<Cell<Value>>()))?;
            values.resize_with(Special::COUNT, || Cell::new(Value::UNSET));
            self.special_values.get_or_init(|| values)
        };
        let slot = values.get(special.index()).ok_or_else(Raised::unset)?;
        let cached = slot.get();
        if cached != Value::UNSET {
            return Ok(cached);
        }
        let value = heap.alloc_str_ascii(special.name())?;
        slot.set(value);
        Ok(value)
    }

    fn values(&self) -> impl Iterator<Item = Value> {
        let specials = self
            .special_values
            .get()
            .into_iter()
            .flat_map(|values| values.iter().map(Cell::get))
            .filter(|&value| value != Value::UNSET);
        let dynamic = (0..self.dynamic.len())
            .filter_map(|index| self.dynamic.entry(index).map(|(_, value, ())| value));
        specials.chain(dynamic)
    }
}

/// The FNV-1a hash. Names are short, and this needs no string object.
#[inline]
fn hash_name(name: &str) -> i64 {
    let hash = name.bytes().fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3)
    });
    hash.cast_signed()
}

/// Compares short identifier byte slices inline to avoid a `bcmp` call on 1..=8 byte names.
#[inline]
fn name_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    if left.len() <= 8 {
        return left.iter().zip(right).all(|(a, b)| a == b);
    }
    left == right
}

/// Returns an address in the part of the Rust stack that is in use.
#[cfg(not(miri))]
#[inline]
fn stack_address() -> usize {
    let marker = 0_u8;
    ptr::from_ref(black_box(&marker)).addr()
}

/// Lets a test see that nothing is left over after an error.
#[cfg(test)]
impl Vm {
    pub const fn is_at_rest(&self) -> bool {
        #[cfg(miri)]
        let stack_clear = self.stack_depth == 0;
        #[cfg(not(miri))]
        let stack_clear = true;
        self.interpreter.is_at_rest()
            && self.no_collection == 0
            && stack_clear
            && self.active_reprs.is_empty()
    }

    pub fn symbol_count(&self) -> usize {
        Special::COUNT.saturating_add(self.symbols.dynamic.len())
    }
}

#[test]
fn table_budget_dynamic_symbol_growth_can_retry_the_same_name() {
    const LIMIT: usize = usize::MAX - 1;
    let mut vm = Vm::try_new(crate::Engine::builder().options, LIMIT).unwrap();
    while vm.symbols.dynamic.has_room() {
        vm.intern(&format!("extra_{}", vm.symbol_count())).unwrap();
    }
    let count = vm.symbol_count();
    let key = vm.heap.alloc_str("pending_symbol").unwrap();
    let before = vm.interrupt().retained();
    let held = LIMIT.strict_sub(before);
    vm.interrupt().charge_memory(held).unwrap();
    assert_eq!(vm.intern_value(key), Err(Raised::Stopped));
    assert!(vm.interrupt().take_memory_denial());
    assert_eq!(vm.find_symbol("pending_symbol"), None);
    assert_eq!(vm.symbol_count(), count);
    vm.interrupt().release_memory(held);
    let symbol = vm.intern_value(key).unwrap();
    assert!(vm.interrupt().retained() > before);
    assert_eq!(vm.find_symbol("pending_symbol"), Some(symbol));
    assert_eq!(vm.symbol_value(symbol), Ok(key));
}
