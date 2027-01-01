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
use crate::protocol::is_sequence;
use crate::table::Table;
use crate::types::function::is_slot_wrapper;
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
// Packed into two words so calls pass `Args` in two processor registers instead of through
// the stack. The registers are, in this order: the positional parameters, the additional
// positional arguments, the keyword-only parameters and the dictionary. If a call has no
// keywords, the last two are missing.
#[derive(Debug, Clone, Copy)]
pub struct Args {
    start: usize,
    /// Bits `0..32`: `count` (registers for positional arguments, including additional ones).
    /// Bits `32..40`: `named` (positional parameters).
    /// Bits `40..48`: `keyword_only` (keyword-only parameters that have a register).
    /// Bit `48`: `has_dict`.
    meta: u64,
}

const _: () = assert!(size_of::<Args>() == 16);
const _: () = assert!(size_of::<usize>() >= size_of::<u32>());

impl Args {
    #[allow(
        clippy::as_conversions,
        reason = "small integers and bool widen cleanly into packed u64 fields"
    )]
    #[inline]
    const fn new(start: usize, count: u32, named: u8, keyword_only: u8, has_dict: bool) -> Self {
        let meta = (count as u64)
            | ((named as u64) << 32)
            | ((keyword_only as u64) << 40)
            | ((has_dict as u64) << 48);
        Self { start, meta }
    }

    /// Builds [`Args`] for a direct positional-only call from the main loop.
    #[allow(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "bytecode calls pass at most u16::MAX + 1 arguments and Parameters::positional <= 255"
    )]
    #[inline]
    pub(crate) const fn direct(start: usize, count: usize, named: usize) -> Self {
        debug_assert!(count <= u32::MAX as usize && named <= u8::MAX as usize);
        Self::new(start, count as u32, named as u8, 0, false)
    }

    #[inline]
    const fn with_start(self, start: usize) -> Self {
        Self {
            start,
            meta: self.meta,
        }
    }

    /// The argument of the parameter with this index. The positional parameters come
    /// first, then the keyword-only ones. Returns `None` if the call did not give it.
    #[inline(never)]
    pub fn get(self, vm: &Vm, index: usize) -> Option<Value> {
        let named = self.named();
        let position = if index < named {
            (index < self.count()).then_some(index)?
        } else {
            let index = index - named;
            (index < self.keyword_only()).then(|| self.keyword_start() + index)?
        };
        let value = vm.interpreter.register(self.start + position);
        (value != Value::UNSET).then_some(value)
    }

    /// The argument of a positional-only parameter with this index, if given.
    #[inline]
    pub fn positional(self, vm: &Vm, index: usize) -> Option<Value> {
        (index < self.count())
            .then(|| vm.interpreter.register(self.start + index))
            .filter(|&value| value != Value::UNSET)
    }

    /// The first argument, which is `self` in a method.
    #[inline]
    pub fn receiver(self, vm: &Vm) -> Value {
        debug_assert!(self.count() > 0);
        let value = vm.interpreter.register(self.start);
        debug_assert!(value != Value::UNSET);
        value
    }

    /// The argument of a parameter that needs one.
    #[inline]
    pub fn required(self, vm: &Vm, index: usize) -> Value {
        // `call_native` has checked that every required positional parameter is present.
        debug_assert!(index < self.named() && index < self.count());
        let value = vm.interpreter.register(self.start + index);
        debug_assert!(value != Value::UNSET);
        value
    }

    /// The number of additional positional arguments.
    #[inline]
    pub const fn rest_len(self) -> usize {
        self.count().saturating_sub(self.named())
    }

    /// One of the additional positional arguments. Counts from 0.
    #[inline]
    pub fn rest(self, vm: &Vm, index: usize) -> Option<Value> {
        (index < self.rest_len())
            .then(|| vm.interpreter.register(self.start + self.named() + index))
    }

    /// The keywords that belong to no parameter, or `None` if the call has no keywords.
    pub fn extra_keywords(self, vm: &Vm) -> Option<Value> {
        self.has_dict().then(|| {
            let position = self.keyword_start() + self.keyword_only();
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

    /// Whether the call used keywords and the function has parameters that need them.
    /// Without them, [`Args::get`] returns `None` for all these parameters.
    #[inline]
    pub const fn has_keyword_only(self) -> bool {
        self.keyword_only() > 0
    }

    /// The register of the first argument.
    #[inline]
    pub const fn start(self) -> usize {
        self.start
    }

    #[allow(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "masked to 32 bits, and usize is at least 32 bits (asserted above)"
    )]
    #[inline]
    const fn count(self) -> usize {
        (self.meta & 0xFFFF_FFFF) as usize
    }

    #[allow(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "masked to 8 bits"
    )]
    #[inline]
    const fn named(self) -> usize {
        ((self.meta >> 32) & 0xFF) as usize
    }

    #[allow(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "masked to 8 bits"
    )]
    #[inline]
    const fn keyword_only(self) -> usize {
        ((self.meta >> 40) & 0xFF) as usize
    }

    #[inline]
    const fn has_dict(self) -> bool {
        ((self.meta >> 48) & 1) != 0
    }

    #[inline]
    const fn keyword_start(self) -> usize {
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
        matches!(self, Self::None) || self.len(vm) == 0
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
    ///
    /// **A collection can happen inside.** The registers keep the arguments alive.
    pub fn call_native(
        &mut self,
        function: &'static NativeSpec,
        kind: NativeKind,
        start: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        self.can_collect(&[]);
        if let NativeKind::Method(id) = kind {
            self.check_receiver(function, id, start, count)?;
        }
        let parameters = &function.parameters;
        let named = parameters.positional.len();
        let fits = count >= to_usize(parameters.required) && (count <= named || parameters.rest);
        if fits && keywords.is_empty(self) {
            let args = Args::new(start, to_count(count)?, to_small(named), 0, false);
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
        if let NativeKind::StaticMethod(id) = kind
            && call.is_new()
            && count > 0
        {
            // `CPython` looks at the class before the other arguments.
            Args::new(start, 1, 1, 0, false).class(self, id)?;
        }
        call.check_counts(self)?;
        let parameters = &function.parameters;
        let named = parameters.positional.len();
        let args = Args::new(
            0,
            // A keyword can fill any of the positional parameters.
            to_count(count.max(named))?,
            to_small(named),
            to_small(parameters.keyword_only.len()),
            parameters.extra_keywords,
        );
        let dict_position = args.keyword_start() + parameters.keyword_only.len();
        let size = dict_position + usize::from(args.has_dict());
        self.with_registers(size, &[], |vm, new| {
            let args = args.with_start(new);
            for index in 0..count {
                let value = vm.interpreter.register(start + index);
                vm.interpreter.set_register(new + index, value);
            }
            if args.has_dict() {
                let table = Table::new();
                let dict = vm.heap.alloc(Dict { table });
                vm.interpreter.set_register(new + dict_position, dict);
            }
            let mut unknown = None;
            let mut twice: Option<usize> = None;
            let mut index = 0;
            while let Some((name, value, next)) = keywords.next(vm, index) {
                index = next;
                match call.bind_keyword(vm, args, name, value)? {
                    Bound::Done => {}
                    Bound::Twice(index) => {
                        twice = Some(twice.map_or(index, |other| other.min(index)));
                    }
                    Bound::Unknown => unknown = unknown.or(Some(name)),
                }
            }
            // `CPython` looks for missing arguments first, and then for those given twice.
            let required = to_usize(parameters.required);
            if let Some(missing) = (count..required).find(|&index| args.get(vm, index).is_none()) {
                return Err(call.missing_argument(vm, missing));
            }
            if let Some(index) = twice {
                return Err(call.given_twice(vm, index));
            }
            if let Some(name) = unknown {
                return Err(call.unknown_keyword(vm, name));
            }
            (function.code)(vm, args)
        })
    }

    /// Checks the first argument of a method, so that its code can rely on the type.
    #[inline]
    pub fn check_receiver(
        &self,
        function: &NativeSpec,
        id: TypeId,
        start: usize,
        count: usize,
    ) -> Result<(), Raised> {
        if count > 0 {
            let receiver = self.interpreter.register(start);
            let actual = self.type_of(receiver);
            if actual == id || id == TypeId::OBJECT || self.is_subclass_slow(actual, id) {
                return Ok(());
            }
            return Err(self.wrong_receiver(function, id, Some(receiver)));
        }
        Err(self.wrong_receiver(function, id, None))
    }

    #[cold]
    #[inline(never)]
    fn wrong_receiver(&self, function: &NativeSpec, id: TypeId, given: Option<Value>) -> Raised {
        let name = function.name;
        let class = &self.type_object(id).name;
        let given = given.map(|value| self.type_name(value));
        Raised::type_error(match (given, is_slot_wrapper(id, name)) {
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

/// What has become of a keyword argument.
enum Bound {
    Done,
    /// The parameter with this index has a positional argument already.
    Twice(usize),
    /// The function has no place for it.
    Unknown,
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
            NativeKind::StaticMethod(_) => {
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
        let class = if self.count > 0 {
            let first = vm.interpreter.register(self.start);
            match vm.heap.get::<Type>(first) {
                Some(class) if self.is_new() => class.id,
                _ => vm.type_of(first),
            }
        } else {
            match self.kind {
                NativeKind::Method(id)
                | NativeKind::ClassMethod(id)
                | NativeKind::StaticMethod(id) => id,
                NativeKind::Function => return name,
            }
        };
        &vm.type_object(vm.type_object(class).layout).name
    }

    /// The name with the class in front of it, if there is one.
    fn full_name(&self, vm: &Vm) -> String {
        let name = self.name(vm);
        match self.kind {
            NativeKind::Method(id) | NativeKind::ClassMethod(id) if name == self.function.name => {
                // A class method has the name of the class that it is called on, and so has a
                // method of `type`.
                let is_of_class = matches!(
                    self.kind,
                    NativeKind::ClassMethod(_) | NativeKind::Method(TypeId::TYPE)
                );
                let class = (is_of_class && self.count > 0)
                    .then(|| vm.heap.get::<Type>(vm.interpreter.register(self.start)))
                    .flatten();
                let id = class.map_or(id, |class| class.id);
                format!("{}.{name}", vm.type_object(id).qualified_name())
            }
            _ => name.to_owned(),
        }
    }

    /// Whether this is a method such as `__add__`, but not a constructor. `CPython` defines
    /// a few special methods like ordinary ones, and their messages differ.
    fn is_operator(&self) -> bool {
        let name = self.function.name;
        matches!(self.kind, NativeKind::Method(id) if is_slot_wrapper(id, name))
            && name != "__init__"
    }

    /// Whether this is `*` of a sequence, which has a function type of its own in `CPython`.
    fn is_repetition(&self) -> bool {
        let is_sequence = matches!(self.kind, NativeKind::Method(id) if is_sequence(id));
        is_sequence && matches!(self.function.name, "__mul__" | "__rmul__" | "__imul__")
    }

    /// Whether this method searches in a part of a text, like `find(sub, start, end)`. In
    /// `CPython`, these read their arguments in a way that has messages of its own.
    fn is_search(&self) -> bool {
        let parameters = &self.function.parameters;
        parameters.positional.last() == Some(&"end") && !parameters.has_names()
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
        let minimum = to_usize(parameters.required).saturating_sub(hidden);
        if !parameters.has_names() {
            if self.keywords > 0 && !parameters.extra_keywords {
                return Err(self.no_keywords(vm));
            }
            if given < minimum || (given > maximum && !parameters.rest) {
                return Err(self.wrong_count(vm, minimum, maximum, given));
            }
            return Ok(());
        }
        let name = self.name(vm);
        // Functions such as `sorted(iterable, /, *, key=None, reverse=False)` check their
        // fixed positional-only parameters with `expected N argument(s), got M`.
        if to_usize(parameters.positional_only) == named
            && minimum == maximum
            && maximum > 0
            && !parameters.rest
            && !parameters.keyword_only.is_empty()
            && given != maximum
        {
            let plural = plural(maximum);
            return Err(Raised::type_error(format!(
                "{name} expected {maximum} argument{plural}, got {given}"
            )));
        }
        // `max(iterable, *others, key=None)` looks for the first argument before the keywords.
        if parameters.rest && to_usize(parameters.positional_only) == named && given < minimum {
            return Err(self.wrong_count(vm, minimum, maximum, given));
        }
        let all = maximum + parameters.keyword_only.len();
        // `*args` take any number, so only the keywords count. `print` names a wrong keyword
        // first.
        let (all, total) = if parameters.rest {
            (parameters.keyword_only.len(), self.keywords)
        } else {
            (all, given + self.keywords)
        };
        if total > all && !parameters.extra_keywords && self.function.name != "print" {
            let has_only_keywords = given == 0 || parameters.rest;
            let keyword = if has_only_keywords { "keyword " } else { "" };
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
            // `CPython` leaves out the name here, also when a space follows it.
            let (bound, expected) = match given < minimum {
                _ if minimum == maximum && maximum < 2 && !self.is_repetition() => ("", maximum),
                _ if minimum == maximum => (" ", maximum),
                true => (" at least ", minimum),
                false => (" at most ", maximum),
            };
            let plural = plural(expected);
            return Raised::type_error(match bound {
                "" => format!("expected {expected} argument{plural}, got {given}"),
                _ => format!(" expected{bound}{expected} argument{plural}, got {given}"),
            });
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
        Raised::type_error(if self.is_search() {
            format!("{name}() takes {bound}{expected} argument{plural} ({given} given)")
        } else {
            format!("{name} expected {bound}{expected} argument{plural}, got {given}")
        })
    }

    fn bind_keyword(
        &self,
        vm: &mut Vm,
        args: Args,
        name: Value,
        value: Value,
    ) -> Result<Bound, Raised> {
        let Some(text) = vm.heap.str(name) else {
            return Err(Raised::type_error("keywords must be strings"));
        };
        let text = text.as_str();
        let parameters = &self.function.parameters;
        let only = to_usize(parameters.positional_only);
        let mut positional = parameters.positional.iter().enumerate().skip(only);
        if let Some((index, _)) = positional.find(|&(_, &parameter)| parameter == text) {
            if index < self.count {
                return Ok(Bound::Twice(index));
            }
            vm.interpreter.set_register(args.start + index, value);
            return Ok(Bound::Done);
        }
        let mut keyword_only = parameters.keyword_only.iter();
        if let Some(index) = keyword_only.position(|&parameter| parameter == text) {
            let position = args.start + args.keyword_start() + index;
            vm.interpreter.set_register(position, value);
            return Ok(Bound::Done);
        }
        let Some(dict) = args.extra_keywords(vm) else {
            return Ok(Bound::Unknown);
        };
        vm.add_keyword(dict, name, value)?;
        Ok(Bound::Done)
    }

    #[cold]
    fn given_twice(&self, vm: &Vm, index: usize) -> Raised {
        let function = self.name(vm);
        let names = self.function.parameters.positional;
        let name = names.get(index).copied().unwrap_or_default();
        let position = (index + 1).saturating_sub(self.hidden());
        Raised::type_error(format!(
            "argument for {function}() given by name ('{name}') and position ({position})"
        ))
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
        crate::types::dict::insert(self, dict, name, value).map(drop)
    }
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

#[cfg(test)]
mod tests {
    use super::Args;

    #[test]
    fn packed_args_round_trip() {
        for (start, count, named, keyword_only, has_dict) in [
            (0, 0, 0, 0, false),
            (7, 3, 2, 1, true),
            (usize::MAX, u32::MAX, u8::MAX, u8::MAX, true),
            (42, u32::MAX, 0, u8::MAX, false),
            (1024, 5, u8::MAX, 0, true),
        ] {
            let args = Args::new(start, count, named, keyword_only, has_dict);
            assert_eq!(args.start(), start);
            assert_eq!(args.count(), usize::try_from(count).unwrap());
            assert_eq!(args.named(), usize::from(named));
            assert_eq!(args.keyword_only(), usize::from(keyword_only));
            assert_eq!(args.has_dict(), has_dict);
            assert_eq!(args.with_start(99).start(), 99);
            assert_eq!(args.with_start(99).meta, args.meta);
        }
    }
}
