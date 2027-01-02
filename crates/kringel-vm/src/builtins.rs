//! The built-in functions.

mod dynamic;

use std::{io, iter, mem};

use crate::error::{ErrorKind, Raised};
use crate::heap::{Bytes, Dict, IteratorState, List, MappingProxy, Set, Str, Type, TypeId, Union};
use crate::native::{Args, Keywords, NativeSpec, Parameters};
use crate::types::int::IntRef;
use crate::types::{
    Comparison, Operator, Special, dict, is_built_in, list, missing_names, proxy, str,
};
use crate::value::{MaybeValue, Value};
use crate::vm::Vm;

/// `heap/objects.rs` knows a [`NativeSpec`] by this name.
pub use crate::native::NativeSpec as BuiltInFunction;

// Most stored programs never request a compiler. Delay allocating these
// functions and their names until a program or the host looks one up.
pub static DYNAMIC: &[NativeSpec] = &[
    NativeSpec::new("compile", dynamic::COMPILE, dynamic::compile),
    NativeSpec::new("eval", dynamic::RUN, dynamic::eval),
    NativeSpec::new(
        "exec",
        dynamic::RUN.keyword_only(&["closure"]),
        dynamic::exec,
    ),
];

pub static BUILT_INS: &[NativeSpec] = &[
    NativeSpec::new("print", PRINT, print),
    NativeSpec::new("len", OBJECT, len),
    NativeSpec::new(
        "iter",
        Parameters::positional(&["object", "sentinel"]).optional(1),
        iter,
    ),
    NativeSpec::new(
        "next",
        Parameters::positional(&["iterator", "default"]).optional(1),
        next,
    ),
    NativeSpec::new("repr", OBJECT, |vm, args| vm.repr(args.required(vm, 0))),
    NativeSpec::new("ascii", OBJECT, |vm, args| vm.ascii(args.required(vm, 0))),
    NativeSpec::new(
        "format",
        Parameters::positional(&["value", "format_spec"]).optional(1),
        format,
    ),
    NativeSpec::new("hash", OBJECT, |vm, args| {
        let hash = vm.hash(args.required(vm, 0))?;
        vm.try_int(hash)
    }),
    NativeSpec::new("id", OBJECT, |vm, args| {
        // Values without an object have bits that no address has.
        let bits = args.required(vm, 0).raw_addr();
        vm.try_int(bits)
    }),
    NativeSpec::new(
        "sorted",
        ITERABLE.keyword_only(&["key", "reverse"]).extra_keywords(),
        sorted,
    ),
    NativeSpec::new("all", ITERABLE, |vm, args| find_truth(vm, args, false)),
    NativeSpec::new("any", ITERABLE, |vm, args| find_truth(vm, args, true)),
    NativeSpec::new(
        "sum",
        Parameters::positional(&["iterable", "start"])
            .optional(1)
            .positional_only(1),
        sum,
    ),
    NativeSpec::new("max", BEST, |vm, args| best(vm, args, Comparison::Gt)),
    NativeSpec::new("min", BEST, |vm, args| best(vm, args, Comparison::Lt)),
    NativeSpec::new("abs", OBJECT, abs),
    NativeSpec::new("divmod", Parameters::positional(&["x", "y"]), divmod),
    NativeSpec::new(
        "pow",
        Parameters::positional(&["base", "exp", "mod"])
            .optional(1)
            .positional_only(0),
        pow,
    ),
    NativeSpec::new(
        "round",
        Parameters::positional(&["number", "ndigits"])
            .optional(1)
            .positional_only(0),
        round,
    ),
    NativeSpec::new("bin", OBJECT, |vm, args| digits(vm, args, "#b")),
    NativeSpec::new("oct", OBJECT, |vm, args| digits(vm, args, "#o")),
    NativeSpec::new("hex", OBJECT, |vm, args| digits(vm, args, "#x")),
    NativeSpec::new("chr", OBJECT, chr),
    NativeSpec::new("ord", OBJECT, ord),
    NativeSpec::new(
        "getattr",
        Parameters::positional(&["object", "name", "default"]).optional(1),
        |vm, args| {
            let object = args.required(vm, 0);
            let name = args.required(vm, 1);
            match args.positional(vm, 2) {
                Some(default) => Ok(vm.find_attr_value(object, name)?.unwrap_or(default)),
                None => vm.get_attr_value(object, name),
            }
        },
    ),
    NativeSpec::new("hasattr", ATTRIBUTE, |vm, args| {
        let found = vm.find_attr_value(args.required(vm, 0), args.required(vm, 1))?;
        Ok(Value::bool(found.is_some()))
    }),
    NativeSpec::new(
        "setattr",
        Parameters::positional(&["object", "name", "value"]),
        |vm, args| {
            vm.set_attr_value(
                args.required(vm, 0),
                args.required(vm, 1),
                args.required(vm, 2),
            )?;
            Ok(Value::NONE)
        },
    ),
    NativeSpec::new("delattr", ATTRIBUTE, |vm, args| {
        vm.delete_attr_value(args.required(vm, 0), args.required(vm, 1))?;
        Ok(Value::NONE)
    }),
    NativeSpec::new("dir", OBJECT.optional(1), dir),
    NativeSpec::new("vars", OBJECT.optional(1), vars),
    NativeSpec::new(
        "isinstance",
        Parameters::positional(&["object", "class_or_tuple"]),
        |vm, args| {
            let (object, class) = (args.required(vm, 0), args.required(vm, 1));
            belongs_to(vm, object, class, Special::InstanceCheck).map(Value::bool)
        },
    ),
    NativeSpec::new(
        "issubclass",
        Parameters::positional(&["cls", "class_or_tuple"]),
        |vm, args| {
            let (derived, class) = (args.required(vm, 0), args.required(vm, 1));
            belongs_to(vm, derived, class, Special::SubclassCheck).map(Value::bool)
        },
    ),
    NativeSpec::new("callable", OBJECT, |vm, args| {
        Ok(Value::bool(is_callable(vm, args.required(vm, 0))))
    }),
];

const OBJECT: Parameters = Parameters::positional(&["object"]);
const ITERABLE: Parameters = Parameters::positional(&["iterable"]);
const ATTRIBUTE: Parameters = Parameters::positional(&["object", "name"]);
/// For `max` and `min`.
const BEST: Parameters = ITERABLE.rest().keyword_only(&["key", "default"]);
const PRINT: Parameters = Parameters::NONE
    .rest()
    .keyword_only(&["sep", "end", "file", "flush"]);

impl Vm {
    /// Gives programs the built-in functions and constants. `types/mod.rs` does the same
    /// for the types.
    pub fn set_up_built_ins(&mut self) -> Result<(), Raised> {
        for spec in BUILT_INS {
            self.add_function(spec)?;
        }
        for (name, value) in [
            ("NotImplemented", Value::NOT_IMPLEMENTED),
            ("Ellipsis", Value::ELLIPSIS),
        ] {
            let name = self.intern(name)?;
            self.interpreter.set_built_in(name, value)?;
        }
        Ok(())
    }
}

/// `len(object)`. Exact built-in containers skip `without_collection` and `sret`.
fn len(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let value = args.required(vm, 0);
    let fast = match vm.type_of(value) {
        TypeId::LIST => vm
            .heap
            .get_exact::<List>(value)
            .map(|list| list.items.len()),
        TypeId::STR => vm.heap.str_exact(value).map(Str::char_len),
        TypeId::TUPLE => vm.heap.tuple_exact(value).map(<[Value]>::len),
        TypeId::DICT => vm
            .heap
            .get_exact::<Dict>(value)
            .map(|dict| dict.table.len()),
        TypeId::SET | TypeId::FROZEN_SET => vm.heap.get::<Set>(value).map(|set| set.table.len()),
        TypeId::BYTES => vm
            .heap
            .get_exact::<Bytes>(value)
            .map(|bytes| bytes.data.len()),
        _ => None,
    };
    if let Some(length) = fast {
        return vm.try_int(length);
    }
    len_slow(vm, value)
}

#[inline(never)]
fn len_slow(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    let length = vm.len(value)?;
    vm.try_int(length)
}

/// `print(*objects, sep=' ', end='\n', file=None, flush=False)`
fn print(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    if args.has_keyword_only() {
        return print_with_options(vm, args);
    }
    let mut target = Target::new(None);
    for index in 0..args.rest_len() {
        vm.check_stop()?;
        vm.charge_step()?;
        if index > 0 {
            target.line.push(' ');
        }
        target.add(vm, args.rest(vm, index).unwrap_or(Value::NONE))?;
    }
    target.line.push('\n');
    target.write(vm)?;
    Ok(Value::NONE)
}

#[inline(never)]
fn print_with_options(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let is_flushing = match args.get(vm, 3) {
        Some(flush) => vm.truth(flush)?,
        None => false,
    };
    let separator = print_option(vm, args, 0, "sep")?;
    let end = print_option(vm, args, 1, "end")?;
    let mut target = Target::new(args.get(vm, 2).filter(|&file| file != Value::NONE));
    for index in 0..args.rest_len() {
        vm.check_stop()?;
        vm.charge_step()?;
        if index > 0 {
            target.put(vm, separator, " ")?;
        }
        target.put(vm, args.rest(vm, index), "")?;
    }
    target.put(vm, end, "\n")?;
    target.write(vm)?;
    match target.file {
        Some(file) if is_flushing => {
            let name = vm.intern("flush")?;
            let flush = vm.get_attr(file, name)?;
            vm.call(flush, &[])?;
        }
        None if is_flushing => {
            let result = vm.output().flush();
            result.map_err(|error| write_error(vm, &error))?;
        }
        _ => {}
    }
    Ok(Value::NONE)
}

/// Reads `sep` or `end`. `None` stands for the usual text.
fn print_option(vm: &Vm, args: Args, index: usize, name: &str) -> Result<Option<Value>, Raised> {
    let value = args.get(vm, index).filter(|&value| value != Value::NONE);
    if let Some(value) = value
        && vm.heap.str(value).is_none()
    {
        let given = vm.type_name(value);
        return Err(Raised::type_error(format!(
            "{name} must be None or a string, not {given}"
        )));
    }
    Ok(value)
}

/// Where one call of `print` writes to.
struct Target {
    /// What is not written yet. This is only for the output of the engine.
    line: String,
    /// An object with a method `write`.
    file: Option<Value>,
}

impl Target {
    /// Longer lines are written in parts.
    const LONG: usize = 1 << 16;

    const fn new(file: Option<Value>) -> Self {
        let line = String::new();
        Self { line, file }
    }

    /// Prints one value, or `default`.
    fn put(&mut self, vm: &mut Vm, value: Option<Value>, default: &str) -> Result<(), Raised> {
        if let Some(file) = self.file {
            let name = vm.intern("write")?;
            let write = vm.get_attr(file, name)?;
            let text = match value {
                Some(value) => vm.str(value)?,
                None => vm.heap.alloc_str(default)?,
            };
            return vm.call(write, &[text]).map(drop);
        }
        if let Some(value) = value {
            return self.add(vm, value);
        }
        self.line.push_str(default);
        Ok(())
    }

    /// Adds one value to the output of the engine.
    fn add(&mut self, vm: &mut Vm, value: Value) -> Result<(), Raised> {
        if self.line.len() > Self::LONG || !is_simple(vm.type_of(value)) {
            // Its `__str__` can print too.
            self.write(vm)?;
        }
        match vm.str(value) {
            Ok(text) => {
                let text = vm.heap.str(text).map_or("", |text| text.as_str());
                self.line.push_str(text);
                Ok(())
            }
            Err(raised) => {
                // CPython has already written the arguments before this one.
                self.write(vm)?;
                Err(raised)
            }
        }
    }

    fn write(&mut self, vm: &mut Vm) -> Result<(), Raised> {
        if self.line.is_empty() {
            return Ok(());
        }
        let result = vm.output().write_all(self.line.as_bytes());
        self.line.clear();
        result.map_err(|error| write_error(vm, &error))
    }
}

/// Whether `str` runs no other code for an object with exactly this type.
const fn is_simple(id: TypeId) -> bool {
    matches!(
        id,
        TypeId::NONE | TypeId::BOOL | TypeId::INT | TypeId::FLOAT | TypeId::STR
    )
}

/// Describes a failed write like `CPython`.
#[cold]
fn write_error(vm: &Vm, error: &io::Error) -> Raised {
    let kind = if error.kind() == io::ErrorKind::BrokenPipe {
        ErrorKind::BrokenPipeError
    } else {
        ErrorKind::OSError
    };
    let message = error.to_string();
    if let Some(code) = error.raw_os_error() {
        // Rust puts the number at the end, and under Miri it does so twice.
        let suffix = format!(" (os error {code})");
        let text = message.trim_end_matches(&suffix);
        let detail = match vm.heap.alloc_str(text) {
            Ok(detail) => detail,
            Err(error) => return error,
        };
        let errno = match vm.try_int(code) {
            Ok(number) => number,
            Err(error) => return error,
        };
        return vm.structured_error(kind, &[errno, detail], |exc| {
            exc.errno = errno;
            exc.strerror = detail;
        });
    }
    Raised::new(kind, message)
}

/// `iter(object)`, or `iter(function, sentinel)`, which calls the function until it
/// returns the sentinel.
fn iter(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let object = args.required(vm, 0);
    let Some(sentinel) = args.get(vm, 1) else {
        return vm.iter_in_registers(object);
    };
    if !is_callable(vm, object) {
        return Err(Raised::type_error("iter(v, w): v must be callable"));
    }
    let function = object;
    let state = IteratorState::Callable { function, sentinel };
    vm.heap.try_alloc_iterator(state)
}

fn next(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let iterator = args.required(vm, 0);
    if let Some(default) = args.get(vm, 1) {
        return Ok(vm.next_in_registers(iterator)?.unwrap_or(default));
    }
    vm.forward_next(iterator)?
        .ok_or_else(|| vm.exhausted(Value::NONE))
}

/// The answer of `isinstance` if no code of the program has a say in it.
#[inline]
fn known_instance(vm: &Vm, value: Value, class: Value) -> Option<bool> {
    let own = vm.type_of(value);
    let id = vm.heap.get::<Type>(class)?.id;
    if own == id {
        return Some(true);
    }
    // Two built-in types can share one type object, so this compares the objects too.
    let is_same = || own == TypeId::BUILT_IN_METHOD && id == TypeId::BUILT_IN_FUNCTION;
    if vm.type_of(class) != TypeId::TYPE {
        return is_same().then_some(true);
    }
    let own_type = vm.type_object(own);
    if own_type.mro.contains(&id) || is_same() {
        return Some(true);
    }
    // An object of a class can say that it has another class.
    (!own_type.flags.has_custom_class()).then_some(false)
}

/// `isinstance` and `issubclass`, which ask the metaclass for a special method.
///
/// Search unions and nested tuples from left to right. An invalid entry after a match
/// never gets checked.
pub fn belongs_to(vm: &mut Vm, value: Value, class: Value, check: Special) -> Result<bool, Raised> {
    let is_instance = check == Special::InstanceCheck;
    if is_instance && let Some(answer) = known_instance(vm, value, class) {
        return Ok(answer);
    }
    if vm.type_of(class) != TypeId::TYPE {
        let class = vm
            .heap
            .get::<Union>(class)
            .map_or(class, |union| union.args);
        if vm.tuple(class).is_some() {
            let context = if is_instance {
                " in __instancecheck__"
            } else {
                " in __subclasscheck__"
            };
            return vm.with_stack_in(context, |vm| {
                let mut index = 0_usize;
                while let Some(&entry) = vm.tuple(class).and_then(|classes| classes.get(index)) {
                    vm.check_stop()?;
                    vm.charge_step()?;
                    if belongs_to(vm, value, entry, check)? {
                        return Ok(true);
                    }
                    index = index.saturating_add(1);
                }
                Ok(false)
            });
        }
        if let Some(answer) = vm.call_special(class, check, &[value])?.into_option() {
            return vm.truth(answer);
        }
    }
    if is_instance {
        has_class(vm, value, class)
    } else {
        has_base(vm, value, class)
    }
}

/// `type.__instancecheck__`, which asks no special method of the class.
pub fn has_class(vm: &mut Vm, value: Value, class: Value) -> Result<bool, Raised> {
    let own = vm.type_of(value);
    let id = vm.heap.get::<Type>(class).map(|class| class.id);
    if let Some(id) = id {
        if vm.is_subclass(own, id) || vm.try_type_value(own)? == class {
            return Ok(true);
        }
        if !vm.type_object(own).flags.has_custom_class() {
            return Ok(false);
        }
    } else if bases(vm, class)?.is_none() {
        let message = "isinstance() arg 2 must be a type, a tuple of types, or a union";
        return Err(Raised::type_error(message));
    }
    // An object can say that it has another class.
    let Some(claimed) = vm.find_attr(value, Special::Class.symbol())? else {
        return Ok(false);
    };
    let Some(id) = id else {
        return is_derived(vm, claimed, class);
    };
    let claimed = vm.heap.get::<Type>(claimed).map(|class| class.id);
    Ok(claimed.is_some_and(|claimed| vm.is_subclass(claimed, id)))
}

/// `type.__subclasscheck__`, which asks no special method of the class.
pub fn has_base(vm: &mut Vm, derived: Value, class: Value) -> Result<bool, Raised> {
    let own = vm.heap.get::<Type>(derived).map(|class| class.id);
    let id = vm.heap.get::<Type>(class).map(|class| class.id);
    if let (Some(own), Some(id)) = (own, id) {
        return Ok(vm.is_subclass(own, id));
    }
    if bases(vm, derived)?.is_none() {
        let message = "issubclass() arg 1 must be a class";
        return Err(Raised::type_error(message));
    }
    if bases(vm, class)?.is_none() {
        let message = "issubclass() arg 2 must be a class, a tuple of classes, or a union";
        return Err(Raised::type_error(message));
    }
    is_derived(vm, derived, class)
}

/// The tuple in `__bases__`. Every object that has one can stand for a class.
fn bases(vm: &mut Vm, class: Value) -> Result<Option<Value>, Raised> {
    let name = vm.intern("__bases__")?;
    let bases = vm.find_attr(class, name)?;
    Ok(bases.filter(|&bases| vm.tuple(bases).is_some()))
}

/// Searches `class` in `derived`, its bases, their bases and so on.
fn is_derived(vm: &mut Vm, mut derived: Value, class: Value) -> Result<bool, Raised> {
    loop {
        vm.check_stop()?;
        vm.charge_step()?;
        if derived == class {
            return Ok(true);
        }
        let Some(bases) = bases(vm, derived)? else {
            return Ok(false);
        };
        match *vm.tuple(bases).unwrap_or_default() {
            [] => return Ok(false),
            [base] => derived = base,
            _ => {
                return vm.with_stack(|vm| {
                    let mut index = 0_usize;
                    while let Some(&base) = vm.tuple(bases).and_then(|bases| bases.get(index)) {
                        if is_derived(vm, base, class)? {
                            return Ok(true);
                        }
                        index = index.saturating_add(1);
                    }
                    Ok(false)
                });
            }
        }
    }
}

fn is_callable(vm: &Vm, value: Value) -> bool {
    vm.type_object(vm.type_of(value)).flags.has_call()
}

/// `format(value, format_spec='')`
fn format(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let spec = match args.get(vm, 1) {
        Some(Value::NONE) => {
            let message = "format() argument 2 must be str, not None";
            return Err(Raised::type_error(message));
        }
        Some(spec) => spec,
        None => vm.heap.alloc_str("")?,
    };
    vm.format(args.required(vm, 0), spec)
}

/// `sorted(iterable, /, *, key=None, reverse=False)`
fn sorted(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let items = vm.list_from(args.required(vm, 0))?;
    // `CPython` reads the iterable first, and then calls `list.sort` with the keywords.
    if let Some(others) = args.extra_keywords(vm)
        && let others = Keywords::Dict(others)
        && let Some((name, ..)) = others.next(vm, 0)
    {
        let known = [args.get(vm, 1), args.get(vm, 2)];
        let known = known.into_iter().flatten().count();
        let count = known.saturating_add(others.len(vm));
        let name = vm.heap.str(name).map_or("", |name| name.as_str());
        return Err(Raised::type_error(if count > 2 {
            format!("sort() takes at most 2 keyword arguments ({count} given)")
        } else {
            format!("'{name}' is an invalid keyword argument for sort()")
        }));
    }
    let key = args.get(vm, 1).filter(|&key| key != Value::NONE);
    let reverse = match args.get(vm, 2) {
        Some(reverse) => vm.truth(reverse)?,
        None => false,
    };
    sort(vm, items, key, reverse)
}

/// Returns a new list with the items of one that nobody else knows.
fn sort(vm: &mut Vm, items: Value, key: Option<Value>, reverse: bool) -> Result<Value, Raised> {
    let items = mem::take(list::items_mut(vm, items)?);
    let items = vm.sort(items, key, reverse)?;
    list::try_new(vm, items)
}

/// `all` searches for a false item and `any` for a true one.
fn find_truth(vm: &mut Vm, args: Args, wanted: bool) -> Result<Value, Raised> {
    let mut answer = !wanted;
    dict::each_item(vm, args.required(vm, 0), &mut |vm, item| {
        if vm.truth(item)? == wanted {
            answer = wanted;
        }
        Ok(answer != wanted)
    })?;
    Ok(Value::bool(answer))
}

/// Metered calls go through the iterator from the start. In particular,
/// the first non-numeric item must not be charged again on fallback.
fn numeric_prefix(vm: &Vm, iterable: Value) -> &[Value] {
    if vm.step_limit.is_some() {
        return &[];
    }
    list::exact_items(vm, iterable).unwrap_or_default()
}

/// The items of an exact list or tuple from `index` on, or all items of anything else.
fn iterate_from(vm: &mut Vm, iterable: Value, index: usize) -> Result<Value, Raised> {
    if index == 0 {
        return vm.iter_in_registers(iterable);
    }
    let state = if vm.type_of(iterable) == TypeId::LIST {
        IteratorState::List {
            list: iterable,
            index,
        }
    } else {
        IteratorState::Tuple {
            tuple: iterable,
            index,
        }
    };
    vm.heap.try_alloc_iterator(state)
}

/// The sum so far.
#[derive(Debug, Clone, Copy)]
enum Sum {
    /// An exact `int`.
    Int(i64),
    /// An exact `float`, and what the additions so far have lost of it.
    Float(f64, f64),
    /// Any other value, which is in a register.
    Other,
}

impl Sum {
    fn new(vm: &Vm, value: Value) -> Self {
        if let Some(number) = value.as_float() {
            return Self::Float(number, 0.0);
        }
        match vm.as_int(value) {
            Some(IntRef::Small(number)) if vm.type_of(value) == TypeId::INT => Self::Int(number),
            _ => Self::Other,
        }
    }

    /// The sum with one more item, if that needs only plain numbers. This runs no other code.
    fn add(self, vm: &Vm, item: Value) -> Option<Self> {
        let number = match vm.as_int(item) {
            Some(IntRef::Small(number)) => Some(number),
            _ => None,
        };
        match self {
            Self::Int(sum) => {
                let is_exact = item.as_small_int().is_some() || is_built_in(vm.type_of(item));
                let number = number.filter(|_| is_exact)?;
                sum.checked_add(number).map(Self::Int)
            }
            Self::Float(sum, lost) => {
                if let Some(number) = item.as_float() {
                    let (sum, error) = add_floats(sum, number);
                    return Some(Self::Float(sum, lost + error));
                }
                // `CPython` does not look at what this loses.
                let number = crate::protocol::small_int_to_float(number?);
                Some(Self::Float(sum + number, lost))
            }
            Self::Other => None,
        }
    }

    /// The sum as an object, if it is not in the register.
    fn value(self, vm: &Vm) -> Result<MaybeValue, Raised> {
        Ok(match self {
            Self::Int(sum) => MaybeValue::some(vm.try_int(sum)?),
            Self::Float(sum, lost) => {
                // Without the check, an infinite sum could become NaN.
                let lost = if lost.is_finite() { lost } else { 0.0 };
                // Adding 0 would turn -0.0 into 0.0.
                MaybeValue::some(Value::float(if lost == 0.0 { sum } else { sum + lost }))
            }
            Self::Other => MaybeValue::NONE,
        })
    }
}

/// Neumaier's addition: the sum of two floats, and what it has lost by rounding.
fn add_floats(left: f64, right: f64) -> (f64, f64) {
    let sum = left + right;
    let lost = if left.abs() >= right.abs() {
        (left - sum) + right
    } else {
        (right - sum) + left
    };
    (sum, lost)
}

/// `sum(iterable, /, start=0)`
fn sum(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let iterable = args.required(vm, 0);
    let start = args.get(vm, 1).unwrap_or(Value::from_i32(0));
    let mut sum = Sum::new(vm, start);
    let mut done = 0_usize;
    // While the items of a list are plain numbers, no other code runs.
    for &item in numeric_prefix(vm, iterable) {
        vm.check_stop()?;
        let Some(next) = sum.add(vm, item) else {
            break;
        };
        sum = next;
        done = done.saturating_add(1);
    }
    let iterator = iterate_from(vm, iterable, done)?;
    let has_text = if vm.heap.str(start).is_some() {
        Some(("strings", "''"))
    } else {
        vm.heap.get::<Bytes>(start).map(|_| ("bytes", "b''"))
    };
    if let Some((name, empty)) = has_text {
        return Err(Raised::type_error(format!(
            "sum() can't sum {name} [use {empty}.join(seq) instead]"
        )));
    }
    vm.with_registers(3, &[start, iterator], |vm, total| {
        while let Some(item) = vm.next_in_registers(iterator)?.into_option() {
            vm.check_stop()?;
            if let Some(next) = sum.add(vm, item) {
                sum = next;
            } else {
                let old = sum.value(vm)?.unwrap_or(vm.interpreter.register(total));
                vm.interpreter.set_register(total, old);
                vm.interpreter.set_register(total.saturating_add(2), item);
                let new = vm.binary_in_registers(Operator::Add, old, item)?;
                vm.interpreter.set_register(total, new);
                // After integers, floats can follow. Everything else stays with `+`.
                sum = match (sum, new.as_float()) {
                    (Sum::Int(_), Some(number)) => Sum::Float(number, 0.0),
                    _ => Sum::Other,
                };
            }
            vm.maybe_collect();
        }
        Ok(sum.value(vm)?.unwrap_or(vm.interpreter.register(total)))
    })
}

/// Whether `item` comes before `best`, for `max` with `>` and for `min` with `<`.
fn is_better(vm: &mut Vm, op: Comparison, item: Value, best: Value) -> Result<bool, Raised> {
    if let (Some(item), Some(best)) = (item.as_small_int(), best.as_small_int()) {
        return Ok(op.accepts(item.cmp(&best)));
    }
    let answer = vm.compare(op, item, best)?;
    vm.truth(answer)
}

/// `max(iterable, *, key=None, default=...)`, `max(a, b, ..., key=None)`, and `min`.
fn best(vm: &mut Vm, args: Args, op: Comparison) -> Result<Value, Raised> {
    let name = if op == Comparison::Gt { "max" } else { "min" };
    let first = args.required(vm, 0);
    let key = args.get(vm, 1).filter(|&key| key != Value::NONE);
    let default = args.get(vm, 2);
    let others = args.rest_len();
    if others > 0 && default.is_some() {
        return Err(Raised::type_error(format!(
            "Cannot specify a default for {name}() with multiple positional arguments"
        )));
    }
    if others > 0 && key.is_none() {
        vm.charge_step()?;
        let mut best = first;
        for index in 0..others {
            vm.check_stop()?;
            vm.charge_step()?;
            let item = args.rest(vm, index).unwrap_or(best);
            if is_better(vm, op, item, best)? {
                best = item;
            }
        }
        return Ok(best);
    }
    let iterable = if others > 0 {
        let others = (0..others).filter_map(|index| args.rest(vm, index));
        let items = iter::once(first).chain(others).collect::<Vec<_>>();
        vm.heap.alloc_tuple(&items)?
    } else {
        first
    };
    // While the items of a list are small integers, no other code runs.
    let mut best = Value::UNSET;
    let mut done = 0_usize;
    if key.is_none() {
        for &item in numeric_prefix(vm, iterable) {
            vm.check_stop()?;
            let Some(number) = item.as_small_int() else {
                break;
            };
            if best
                .as_small_int()
                .is_none_or(|best| op.accepts(number.cmp(&best)))
            {
                best = item;
            }
            done = done.saturating_add(1);
        }
    }
    let iterator = iterate_from(vm, iterable, done)?;
    // The best item, its key and the iterator, which keeps the tuple from above.
    let best = vm.with_registers(3, &[best, best, iterator], |vm, position| {
        let key_position = position.saturating_add(1);
        dict::each_next(vm, iterator, &mut |vm, item| {
            let item_key = match key {
                Some(key) => vm.call(key, &[item])?,
                None => item,
            };
            let best_key = vm.interpreter.register(key_position);
            if best_key == Value::UNSET || is_better(vm, op, item_key, best_key)? {
                vm.interpreter.set_register(position, item);
                vm.interpreter.set_register(key_position, item_key);
            }
            Ok(true)
        })?;
        Ok::<_, Raised>(vm.interpreter.register(position))
    })?;
    if best != Value::UNSET {
        return Ok(best);
    }
    default.ok_or_else(|| Raised::value_error(format!("{name}() iterable argument is empty")))
}

/// `abs(x)`
fn abs(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let value = args.required(vm, 0);
    if let Some(number) = value.as_small_int() {
        return vm.try_int(number.unsigned_abs());
    }
    if let Some(number) = value.as_float() {
        return Ok(Value::float(number.abs()));
    }
    let answer = vm.call_special(value, Special::Abs, &[])?;
    answer.ok_or_else(|| {
        let name = vm.type_name(value);
        Raised::type_error(format!("bad operand type for abs(): '{name}'"))
    })
}

/// `divmod(x, y)`, which asks both types like an operator.
fn divmod(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let (left, right) = (args.required(vm, 0), args.required(vm, 1));
    let (left_type, right_type) = (vm.type_of(left), vm.type_of(right));
    let attempts = [
        (left, Special::DivMod, right),
        (right, Special::RDivMod, left),
    ];
    // `Vm::binary_as_numbers` has the same rule.
    let is_right_first = left_type != right_type
        && vm.is_subclass(right_type, left_type)
        && vm.special_value_of(right_type, Special::RDivMod)?
            != vm.special_value_of(left_type, Special::RDivMod)?;
    let order = if is_right_first { [1, 0] } else { [0, 1] };
    for index in order {
        // Two objects of one type have the same methods, so the second one is not asked.
        if index == 1 && left_type == right_type {
            continue;
        }
        let Some(&(value, method, other)) = attempts.get(index) else {
            continue;
        };
        let answer = vm.call_special(value, method, &[other])?;
        let answer = answer.filter(|answer| answer != Value::NOT_IMPLEMENTED);
        if let Some(answer) = answer.into_option() {
            return Ok(answer);
        }
    }
    let (left, right) = (vm.type_name(left), vm.type_name(right));
    Err(Raised::type_error(format!(
        "unsupported operand type(s) for divmod(): '{left}' and '{right}'"
    )))
}

/// `pow(base, exp, mod=None)`
fn pow(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let (base, exponent) = (args.required(vm, 0), args.required(vm, 1));
    let modulus = args.get(vm, 2).filter(|&modulus| modulus != Value::NONE);
    let Some(modulus) = modulus else {
        return vm.binary(Operator::Pow, base, exponent);
    };
    // With a modulus, `CPython` never calls `__rpow__`.
    let answer = vm.call_special(base, Special::Pow, &[exponent, modulus])?;
    let base_type = vm.type_of(base);
    if answer.is_none() && vm.has_special_of(base_type, Special::RPow) {
        // This is what `CPython` does with a class that has only `__rpow__`.
        return Err(Raised::attribute_error("__pow__"));
    }
    let answer = answer.filter(|answer| answer != Value::NOT_IMPLEMENTED);
    if let Some(answer) = answer.into_option() {
        return Ok(answer);
    }
    // Now the other types can answer. A class with a method of its own does so only for its
    // own objects, but `int` and `float` look at all three numbers.
    for value in [exponent, modulus] {
        if has_power_of(vm, value, TypeId::FLOAT)? {
            let message = "pow() 3rd argument not allowed unless all arguments are integers";
            return Err(Raised::type_error(message));
        }
        if vm.as_int(base).is_some() && has_power_of(vm, value, TypeId::INT)? {
            let power = vm.special_value_of(TypeId::INT, Special::Pow)?;
            let numbers = [exponent, modulus];
            let answer = vm.call_special_entry(TypeId::INT, base, power, &numbers)?;
            if answer != Value::NOT_IMPLEMENTED {
                return Ok(answer);
            }
        }
    }
    let [base, exponent, modulus] = [base, exponent, modulus].map(|value| vm.type_name(value));
    Err(Raised::type_error(format!(
        "unsupported operand type(s) for ** or pow(): '{base}', '{exponent}', '{modulus}'"
    )))
}

/// Whether a number has the methods for `**` from this built-in type.
fn has_power_of(vm: &mut Vm, number: Value, built_in: TypeId) -> Result<bool, Raised> {
    let class = vm.type_of(number);
    for method in [Special::Pow, Special::RPow] {
        if vm.special_value_of(class, method)? != vm.special_value_of(built_in, method)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `round(number, ndigits=None)`
fn round(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let number = args.required(vm, 0);
    let digits = args.get(vm, 1).filter(|&digits| digits != Value::NONE);
    let answer = vm.call_special(number, Special::Round, digits.as_slice())?;
    answer.ok_or_else(|| {
        let name = vm.type_name(number);
        Raised::type_error(format!("type {name} doesn't define __round__ method"))
    })
}

/// `bin`, `oct` and `hex`
fn digits(vm: &mut Vm, args: Args, spec: &str) -> Result<Value, Raised> {
    let number = vm.index(args.required(vm, 0))?;
    let spec = vm.heap.alloc_str(spec)?;
    vm.format(number, spec)
}

/// `chr(i)`
fn chr(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let number = vm.index(args.required(vm, 0))?;
    let number = match vm.as_int(number) {
        Some(IntRef::Small(number)) => i32::try_from(number).ok(),
        _ => None,
    };
    let number = number.ok_or_else(|| {
        let message = "Python int too large to convert to C int";
        Raised::new(ErrorKind::OverflowError, message)
    })?;
    let code = u32::try_from(number).ok();
    let code = code.filter(|&code| code <= u32::from(char::MAX));
    let code = code.ok_or_else(|| Raised::value_error("chr() arg not in range(0x110000)"))?;
    let character = char::from_u32(code).ok_or_else(|| {
        let message = "lone surrogates are not supported";
        Raised::new(ErrorKind::NotImplementedError, message)
    })?;
    str::from_char(vm, character)
}

/// `ord(c)`
fn ord(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let value = args.required(vm, 0);
    let (length, code) = if let Some(text) = vm.heap.str(value) {
        let first = text.as_str().chars().next();
        (text.char_len(), first.map_or(0, u32::from))
    } else if let Some(bytes) = vm.heap.get::<Bytes>(value) {
        let first = bytes.data.first();
        (bytes.data.len(), first.map_or(0, |&byte| byte.into()))
    } else {
        let name = vm.type_name(value);
        return Err(Raised::type_error(format!(
            "ord() expected string of length 1, but {name} found"
        )));
    };
    if length != 1 {
        return Err(Raised::type_error(format!(
            "ord() expected a character, but string of length {length} found"
        )));
    }
    vm.try_int(code)
}

/// `dir(object)`, the sorted names of all attributes.
fn dir(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let Some(object) = args.get(vm, 0) else {
        let namespace = running_namespace(vm, "'dir' without an argument")?;
        let names = vm.list_from(namespace)?;
        return sort(vm, names, None, false);
    };
    let names = vm.call_special(object, Special::Dir, &[])?.into_option();
    let names = names.ok_or_else(|| Raised::type_error("object does not provide __dir__"))?;
    let names = vm.with_roots(&[names], |vm| vm.list_from(names))?;
    sort(vm, names, None, false)
}

/// `object.__dir__`
pub fn dir_of_object(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let names = attribute_names(vm, args.receiver(vm), false)?;
    vm.with_roots(&[names], |vm| vm.list_from(names))
}

/// `type.__dir__`
pub fn dir_of_class(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let names = attribute_names(vm, args.receiver(vm), true)?;
    vm.with_roots(&[names], |vm| vm.list_from(names))
}

/// Returns a dictionary with the names of the attributes as keys. `type` finds the names in
/// the class itself, and `object` in the object and its class.
fn attribute_names(vm: &mut Vm, object: Value, is_class: bool) -> Result<Value, Raised> {
    let names = dict::try_new(vm)?;
    let class = if is_class {
        object
    } else {
        let name = vm.intern("__dict__")?;
        if let Some(own) = vm.find_attr(object, name)? {
            let is_view = vm.heap.get::<MappingProxy>(own).is_some();
            let own = if is_view { proxy::copy(vm, own)? } else { own };
            if vm.layout_of(own) == TypeId::DICT {
                vm.without_collection(|vm| dict::merge(vm, names, own))?;
            }
        }
        vm.find_attr(object, Special::Class.symbol())?
            .unwrap_or(Value::NONE)
    };
    let Some(id) = vm.heap.get::<Type>(class).map(|class| class.id) else {
        return Ok(names);
    };
    vm.ensure_mro_filled(id)?;
    for id in vm.type_object(id).mro.to_vec() {
        let mut position = 0_usize;
        while let Some((name, _)) = vm.type_object(id).attributes.entry(position) {
            vm.charge_step()?;
            position = position.saturating_add(1);
            let name = vm.symbol_value(name)?;
            dict::insert(vm, names, name, Value::NONE)?;
        }
        // This one belongs to `type`, but reading it raises an `AttributeError`.
        let hidden = (id == TypeId::TYPE).then_some("__abstractmethods__");
        for name in missing_names(id).chain(hidden) {
            vm.charge_step()?;
            let name = vm.heap.alloc_str(name)?;
            dict::insert(vm, names, name, Value::NONE)?;
        }
    }
    Ok(names)
}

/// The variables of a class body. Functions and modules have no dictionary for them yet, and
/// `locals` will need the same one.
fn running_namespace(vm: &Vm, feature: &str) -> Result<Value, Raised> {
    let namespace = vm.interpreter.running_namespace();
    namespace.ok_or_else(|| Raised::not_supported(feature))
}

/// `vars(object)`
fn vars(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let Some(object) = args.get(vm, 0) else {
        return running_namespace(vm, "'vars' without an argument");
    };
    let name = vm.intern("__dict__")?;
    let attributes = vm.find_attr(object, name)?;
    attributes.ok_or_else(|| Raised::type_error("vars() argument must have __dict__ attribute"))
}
