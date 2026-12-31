//! Functions that are written in Rust, and how they get their arguments.
//!
//! A [`NativeSpec`] describes the parameters, and [`Vm::call_native`] checks each call
//! against it. So the Rust code never sees a wrong number of arguments or an unknown
//! keyword, and all functions raise the errors of `CPython`.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "numbers of arguments are far below the limits of usize"
)]

use crate::error::Raised;
use crate::heap::{Dict, NativeKind, Type, TypeId};
use crate::table::Table;
use crate::types::Comparison;
use crate::value::Value;
use crate::vm::Vm;

/// The code of a built-in function.
pub type NativeCode = fn(&mut Vm, Args) -> Result<Value, Raised>;

/// A function that is written in Rust.
pub struct NativeSpec {
    pub name: &'static str,
    pub parameters: Parameters,
    pub code: NativeCode,
}

impl NativeSpec {
    pub const fn new(name: &'static str, parameters: Parameters, code: NativeCode) -> Self {
        Self {
            name,
            parameters,
            code,
        }
    }
}

/// The parameters of a function. For a method, `self` is the first one.
///
/// Start with [`Parameters::positional`] and add the rest:
///
/// ```ignore
/// // def split(self, /, sep=None, maxsplit=-1)
/// Parameters::positional(&["self", "sep", "maxsplit"]).optional(2).positional_only(1)
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Parameters {
    pub positional: &'static [&'static str],
    /// This many of the first parameters cannot be given by name.
    pub positional_only: u8,
    /// This many of the first parameters need an argument.
    pub required: u8,
    /// Accepts more positional arguments, like `*args`.
    pub rest: bool,
    /// They never need an argument.
    pub keyword_only: &'static [&'static str],
    /// Accepts other keywords, like `**kwargs`.
    pub extra_keywords: bool,
}

impl Parameters {
    pub const NONE: Self = Self::positional(&[]);

    /// For methods without other parameters.
    pub const SELF: Self = Self::positional(&["self"]);

    /// Parameters that all need an argument and cannot be given by name.
    #[allow(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a wrong number does not compile, because this runs in constants"
    )]
    pub const fn positional(names: &'static [&'static str]) -> Self {
        assert!(names.len() <= 255, "too many parameters");
        Self {
            positional: names,
            positional_only: names.len() as u8,
            required: names.len() as u8,
            rest: false,
            keyword_only: &[],
            extra_keywords: false,
        }
    }

    /// Lets the last `count` positional parameters go without an argument.
    #[must_use]
    pub const fn optional(self, count: u8) -> Self {
        let required = self.required.saturating_sub(count);
        Self { required, ..self }
    }

    /// Lets all positional parameters after the first `count` be given by name too.
    #[must_use]
    pub const fn positional_only(self, count: u8) -> Self {
        Self {
            positional_only: count,
            ..self
        }
    }

    #[must_use]
    pub const fn rest(self) -> Self {
        Self { rest: true, ..self }
    }

    #[must_use]
    pub const fn keyword_only(self, names: &'static [&'static str]) -> Self {
        assert!(names.len() <= 255, "too many parameters");
        Self {
            keyword_only: names,
            ..self
        }
    }

    #[must_use]
    pub const fn extra_keywords(self) -> Self {
        Self {
            extra_keywords: true,
            ..self
        }
    }

    const fn has_names(&self) -> bool {
        let named = self.positional.len();
        !self.keyword_only.is_empty() || (named > 0 && to_usize(self.positional_only) < named)
    }
}

/// The arguments of one call: a range of registers.
///
/// They stay the same while the function runs, also when the stack moves or a collection
/// runs. Reading one again costs little, so do that instead of keeping values across
/// [`Vm::fold`].
//
// The registers are, in this order: the positional parameters, the additional positional
// arguments, the keyword-only parameters and the dictionary. If a call has no keywords,
// the last two are missing.
#[derive(Debug, Clone, Copy)]
pub struct Args {
    start: usize,
    /// The number of registers for positional arguments, with the additional ones. The
    /// registers of parameters without an argument are unset.
    count: u32,
    /// The number of positional parameters.
    named: u8,
    /// The number of keyword-only parameters that have a register.
    keyword_only: u8,
    has_dict: bool,
}

const _: () = assert!(size_of::<Args>() == 16);

impl Args {
    /// The argument of the parameter with this index. The positional parameters come
    /// first, then the keyword-only ones. Returns `None` if the call did not give it.
    #[inline]
    pub fn get(self, vm: &Vm, index: usize) -> Option<Value> {
        let named = to_usize(self.named);
        let position = if index < named {
            (index < self.count()).then_some(index)?
        } else {
            let index = index - named;
            (index < to_usize(self.keyword_only)).then(|| self.keyword_start() + index)?
        };
        let value = vm.interpreter.register(self.start + position);
        (value != Value::UNSET).then_some(value)
    }

    /// The first argument, which is `self` in a method.
    #[inline]
    pub fn receiver(self, vm: &Vm) -> Value {
        vm.interpreter.register(self.start)
    }

    /// The argument of a parameter that needs one.
    #[inline]
    pub fn required(self, vm: &Vm, index: usize) -> Value {
        // `call_native` has checked that it exists.
        self.get(vm, index).unwrap_or(Value::NONE)
    }

    /// The number of additional positional arguments.
    #[inline]
    pub fn rest_len(self) -> usize {
        self.count().saturating_sub(to_usize(self.named))
    }

    /// One of the additional positional arguments. Counts from 0.
    #[inline]
    pub fn rest(self, vm: &Vm, index: usize) -> Option<Value> {
        (index < self.rest_len()).then(|| {
            vm.interpreter
                .register(self.start + to_usize(self.named) + index)
        })
    }

    /// The keywords that belong to no parameter, or `None` if the call has no keywords.
    pub fn extra_keywords(self, vm: &Vm) -> Option<Value> {
        self.has_dict.then(|| {
            let position = self.keyword_start() + to_usize(self.keyword_only);
            vm.interpreter.register(self.start + position)
        })
    }

    /// The class that `__new__` must create an object of: `base` or a subclass. It is the
    /// first argument.
    pub fn class(self, vm: &Vm, base: TypeId) -> Result<TypeId, Raised> {
        let value = self.receiver(vm);
        let name = &vm.type_object(base).name;
        let Some(class) = vm.heap.get::<Type>(value) else {
            let given = vm.type_name(value);
            return Err(Raised::type_error(format!(
                "{name}.__new__(X): X is not a type object ({given})"
            )));
        };
        if !vm.is_subclass(class.id, base) {
            let given = &vm.type_object(class.id).name;
            return Err(Raised::type_error(format!(
                "{name}.__new__({given}): {given} is not a subtype of {name}"
            )));
        }
        Ok(class.id)
    }

    /// The register of the first argument.
    pub const fn start(self) -> usize {
        self.start
    }

    fn count(self) -> usize {
        usize::try_from(self.count).unwrap_or(usize::MAX)
    }

    fn keyword_start(self) -> usize {
        self.count()
    }
}

/// The keyword arguments of a call.
#[derive(Debug, Clone, Copy)]
pub enum Keywords {
    None,
    /// A tuple of names. The values are in the registers from `first` on.
    Named {
        names: Value,
        first: usize,
    },
    /// A dictionary. It must be a root during the call.
    Dict(Value),
}

impl Keywords {
    #[inline]
    pub fn len(self, vm: &Vm) -> usize {
        match self {
            Self::None => 0,
            Self::Named { names, .. } => vm.tuple(names).map_or(0, <[Value]>::len),
            Self::Dict(dict) => vm.heap.get::<Dict>(dict).map_or(0, |dict| dict.table.len()),
        }
    }

    #[inline]
    pub fn is_empty(self, vm: &Vm) -> bool {
        self.len(vm) == 0
    }

    /// Returns the name and the value of the first keyword from `index` on, and the index
    /// after it.
    pub fn next(self, vm: &Vm, index: usize) -> Option<(Value, Value, usize)> {
        match self {
            Self::None => None,
            Self::Named { names, first } => {
                let &name = vm.tuple(names)?.get(index)?;
                Some((name, vm.interpreter.register(first + index), index + 1))
            }
            Self::Dict(dict) => {
                let table = &vm.heap.get::<Dict>(dict)?.table;
                let index = table.next_index(index)?;
                let (_, name, value) = table.entry(index)?;
                Some((name, value, index + 1))
            }
        }
    }
}

impl Vm {
    /// Calls a built-in function with the `count` registers from `start` on.
    pub fn call_native(
        &mut self,
        function: &'static NativeSpec,
        kind: NativeKind,
        start: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        if let NativeKind::Method(id) = kind {
            self.check_receiver(function, id, start, count)?;
        }
        let parameters = &function.parameters;
        let named = parameters.positional.len();
        let fits = count >= to_usize(parameters.required) && (count <= named || parameters.rest);
        if fits && keywords.is_empty(self) {
            let args = Args {
                start,
                count: to_count(count)?,
                named: to_small(named),
                keyword_only: 0,
                has_dict: false,
            };
            return (function.code)(self, args);
        }
        self.bind_and_call(function, kind, start, count, keywords)
    }

    /// Moves the arguments to registers in the order of [`Args`].
    #[inline(never)]
    fn bind_and_call(
        &mut self,
        function: &'static NativeSpec,
        kind: NativeKind,
        start: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        let call = NativeCall {
            function,
            kind,
            start,
            count,
            keywords: keywords.len(self),
        };
        call.check_counts(self)?;
        let parameters = &function.parameters;
        let named = parameters.positional.len();
        let args = Args {
            start: 0,
            // A keyword can fill any of the positional parameters.
            count: to_count(count.max(named))?,
            named: to_small(named),
            keyword_only: to_small(parameters.keyword_only.len()),
            has_dict: parameters.extra_keywords,
        };
        let dict_position = args.keyword_start() + parameters.keyword_only.len();
        let size = dict_position + usize::from(args.has_dict);
        self.with_registers(size, [], |vm, new| {
            let args = Args { start: new, ..args };
            for index in 0..count {
                let value = vm.interpreter.register(start + index);
                vm.interpreter.set_register(new + index, value);
            }
            if args.has_dict {
                let table = Table::new();
                let dict = vm.heap.alloc(Dict { table });
                vm.interpreter.set_register(new + dict_position, dict);
            }
            let mut unknown = None;
            let mut index = 0;
            while let Some((name, value, next)) = keywords.next(vm, index) {
                index = next;
                if !call.bind_keyword(vm, args, name, value)? {
                    unknown = unknown.or(Some(name));
                }
            }
            // `CPython` looks for missing arguments first.
            let required = to_usize(parameters.required);
            if let Some(missing) = (count..required).find(|&index| args.get(vm, index).is_none()) {
                return Err(call.missing_argument(vm, missing));
            }
            if let Some(name) = unknown {
                return Err(call.unknown_keyword(vm, name));
            }
            (function.code)(vm, args)
        })
    }

    /// Checks the first argument of a method, so that its code can rely on the type.
    #[inline]
    fn check_receiver(
        &self,
        function: &NativeSpec,
        id: TypeId,
        start: usize,
        count: usize,
    ) -> Result<(), Raised> {
        let receiver = self.interpreter.register(start);
        if count > 0 && (id == TypeId::OBJECT || self.is_instance(receiver, id)) {
            return Ok(());
        }
        Err(self.wrong_receiver(function, id, (count > 0).then_some(receiver)))
    }

    #[cold]
    #[inline(never)]
    fn wrong_receiver(&self, function: &NativeSpec, id: TypeId, given: Option<Value>) -> Raised {
        let name = function.name;
        let class = &self.type_object(id).name;
        let given = given.map(|value| self.type_name(value));
        Raised::type_error(match (given, is_special(name)) {
            (Some(given), true) => {
                format!("descriptor '{name}' requires a '{class}' object but received a '{given}'")
            }
            (Some(given), false) => format!(
                "descriptor '{name}' for '{class}' objects doesn't apply to a '{given}' object"
            ),
            (None, true) => {
                format!("descriptor '{name}' of '{class}' object needs an argument")
            }
            (None, false) => format!("unbound method {class}.{name}() needs an argument"),
        })
    }
}

/// Everything about a call that an error message needs.
struct NativeCall {
    function: &'static NativeSpec,
    kind: NativeKind,
    start: usize,
    count: usize,
    /// The number of keyword arguments.
    keywords: usize,
}

/// `CPython` has several ways to define a built-in function, and each has its own
/// messages. These follow the most common way for each list of parameters.
impl NativeCall {
    /// The first parameter of methods, which messages do not count.
    const fn hidden(&self) -> usize {
        match self.kind {
            NativeKind::Method(_) | NativeKind::ClassMethod(_) => 1,
            NativeKind::Function => 0,
            NativeKind::StaticMethod => {
                if self.is_new() {
                    1
                } else {
                    0
                }
            }
        }
    }

    const fn is_new(&self) -> bool {
        matches!(self.function.name.as_bytes(), b"__new__")
    }

    /// The name in messages. A constructor has the name of its class.
    fn name<'vm>(&self, vm: &'vm Vm) -> &'vm str {
        let name = self.function.name;
        if name != "__new__" && name != "__init__" {
            return name;
        }
        let first = vm.interpreter.register(self.start);
        let class = match vm.heap.get::<Type>(first) {
            Some(class) if self.is_new() => class.id,
            _ => vm.type_of(first),
        };
        &vm.type_object(vm.type_object(class).layout).name
    }

    /// The name with the class in front of it, if there is one.
    fn full_name(&self, vm: &Vm) -> String {
        let name = self.name(vm);
        match self.kind {
            NativeKind::Method(id) | NativeKind::ClassMethod(id) if name == self.function.name => {
                format!("{}.{name}", vm.type_object(id).name)
            }
            _ => name.to_owned(),
        }
    }

    /// Whether this is a method such as `__add__`, but not a constructor.
    fn is_operator(&self) -> bool {
        matches!(self.kind, NativeKind::Method(_))
            && is_special(self.function.name)
            && self.function.name != "__init__"
    }

    fn check_counts(&self, vm: &Vm) -> Result<(), Raised> {
        let parameters = &self.function.parameters;
        let hidden = self.hidden();
        let named = parameters.positional.len();
        let maximum = named.saturating_sub(hidden);
        let given = self.count.saturating_sub(hidden);
        if self.count < hidden {
            let mut name = self.full_name(vm);
            if self.is_new() {
                name.push_str(".__new__");
            }
            return Err(Raised::type_error(format!(
                "{name}(): not enough arguments"
            )));
        }
        if !parameters.has_names() {
            if self.keywords > 0 && !parameters.extra_keywords {
                return Err(self.no_keywords(vm));
            }
            let minimum = to_usize(parameters.required).saturating_sub(hidden);
            if given < minimum || (given > maximum && !parameters.rest) {
                return Err(self.wrong_count(vm, minimum, maximum, given));
            }
            return Ok(());
        }
        let all = maximum + parameters.keyword_only.len();
        let total = given + self.keywords;
        let name = self.name(vm);
        if total > all && !parameters.rest && !parameters.extra_keywords {
            let keyword = if given == 0 { "keyword " } else { "" };
            let plural = plural(all);
            return Err(Raised::type_error(format!(
                "{name}() takes at most {all} {keyword}argument{plural} ({total} given)"
            )));
        }
        if given > maximum && !parameters.rest {
            return Err(Raised::type_error(if maximum == 0 {
                format!("{name}() takes no positional arguments")
            } else {
                let plural = plural(maximum);
                format!(
                    "{name}() takes at most {maximum} positional argument{plural} ({given} given)"
                )
            }));
        }
        Ok(())
    }

    #[cold]
    fn no_keywords(&self, vm: &Vm) -> Raised {
        if self.is_operator() {
            let name = self.function.name;
            return Raised::type_error(format!("wrapper {name}() takes no keyword arguments"));
        }
        let name = self.full_name(vm);
        Raised::type_error(format!("{name}() takes no keyword arguments"))
    }

    /// The error of a function whose parameters have no names.
    #[cold]
    fn wrong_count(&self, vm: &Vm, minimum: usize, maximum: usize, given: usize) -> Raised {
        let is_exact = minimum == maximum && !self.function.parameters.rest;
        if self.is_operator() {
            let expected = if given < minimum { minimum } else { maximum };
            let plural = plural(expected);
            return Raised::type_error(format!(
                "expected {expected} argument{plural}, got {given}"
            ));
        }
        let is_constructor = self.name(vm) != self.function.name;
        if is_exact && maximum == 0 {
            let name = self.full_name(vm);
            return Raised::type_error(format!("{name}() takes no arguments ({given} given)"));
        }
        if is_exact && maximum == 1 && !is_constructor {
            let name = self.full_name(vm);
            return Raised::type_error(format!(
                "{name}() takes exactly one argument ({given} given)"
            ));
        }
        let (bound, expected) = match given < minimum {
            _ if is_exact => ("", maximum),
            true => ("at least ", minimum),
            false => ("at most ", maximum),
        };
        let name = self.name(vm);
        let plural = plural(expected);
        Raised::type_error(format!(
            "{name} expected {bound}{expected} argument{plural}, got {given}"
        ))
    }

    /// Returns `false` if the function has no place for the keyword.
    fn bind_keyword(
        &self,
        vm: &mut Vm,
        args: Args,
        name: Value,
        value: Value,
    ) -> Result<bool, Raised> {
        let Some(text) = vm.heap.str(name) else {
            return Err(Raised::type_error("keywords must be strings"));
        };
        let text = text.as_str();
        let parameters = &self.function.parameters;
        let only = to_usize(parameters.positional_only);
        let mut positional = parameters.positional.iter().enumerate().skip(only);
        if let Some((index, _)) = positional.find(|&(_, &parameter)| parameter == text) {
            if index < self.count {
                let function = self.name(vm);
                let position = index + 1 - self.hidden();
                return Err(Raised::type_error(format!(
                    "argument for {function}() given by name ('{text}') and position ({position})"
                )));
            }
            vm.interpreter.set_register(args.start + index, value);
            return Ok(true);
        }
        let mut keyword_only = parameters.keyword_only.iter();
        if let Some(index) = keyword_only.position(|&parameter| parameter == text) {
            let position = args.start + args.keyword_start() + index;
            vm.interpreter.set_register(position, value);
            return Ok(true);
        }
        let Some(dict) = args.extra_keywords(vm) else {
            return Ok(false);
        };
        vm.add_keyword(dict, name, value)?;
        Ok(true)
    }

    #[cold]
    fn unknown_keyword(&self, vm: &Vm, name: Value) -> Raised {
        let text = vm.heap.str(name).map_or("", |text| text.as_str());
        let function = self.name(vm);
        Raised::type_error(format!(
            "'{text}' is an invalid keyword argument for {function}()"
        ))
    }

    #[cold]
    fn missing_argument(&self, vm: &Vm, index: usize) -> Raised {
        let parameters = &self.function.parameters;
        let name = self.name(vm);
        let hidden = self.hidden();
        let only = to_usize(parameters.positional_only);
        if index < only {
            let minimum = only
                .min(to_usize(parameters.required))
                .saturating_sub(hidden);
            let is_exact = only == parameters.positional.len();
            let bound = if is_exact { "exactly" } else { "at least" };
            let given = self.count.saturating_sub(hidden);
            let plural = plural(minimum);
            return Raised::type_error(format!(
                "{name}() takes {bound} {minimum} positional argument{plural} ({given} given)"
            ));
        }
        let parameter = parameters
            .positional
            .get(index)
            .copied()
            .unwrap_or_default();
        let position = (index + 1).saturating_sub(hidden);
        Raised::type_error(format!(
            "{name}() missing required argument '{parameter}' (pos {position})"
        ))
    }
}

impl Vm {
    /// Adds a keyword to a new dictionary. Equal names replace each other.
    pub fn add_keyword(&mut self, dict: Value, name: Value, value: Value) -> Result<(), Raised> {
        let hash = self.hash(name)?;
        let mut search = crate::table::Search::new();
        loop {
            let table = self.heap.get::<Dict>(dict).map(|dict| &dict.table);
            let candidate = table.and_then(|table| table.candidate(hash, &mut search));
            let Some((index, key)) = candidate else {
                break;
            };
            // Strings of subclasses can have an `__eq__` of their own.
            let is_equal = self.compare(Comparison::Eq, key, name)?;
            if self.truth(is_equal)? {
                if let Some(dict) = self.heap.get_mut::<Dict>(dict) {
                    dict.table.set(index, value);
                }
                return Ok(());
            }
        }
        let Some(dict) = self.heap.get_mut::<Dict>(dict) else {
            return Ok(());
        };
        let before = dict.table.owned_bytes();
        let added = dict.table.insert_new(hash, name, value);
        let grown = dict.table.owned_bytes().saturating_sub(before);
        self.heap.grew(grown);
        added.map_err(|_| Raised::memory_error())
    }
}

/// Whether this is a name such as `__add__`.
fn is_special(name: &str) -> bool {
    name.starts_with("__") && name.ends_with("__")
}

const fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

#[allow(clippy::as_conversions, reason = "a `const fn` cannot call `from`")]
const fn to_usize(number: u8) -> usize {
    number as usize
}

/// The constructors of [`Parameters`] have checked the number.
fn to_small(number: usize) -> u8 {
    u8::try_from(number).unwrap_or(u8::MAX)
}

fn to_count(count: usize) -> Result<u32, Raised> {
    u32::try_from(count).map_err(|_| Raised::memory_error())
}
