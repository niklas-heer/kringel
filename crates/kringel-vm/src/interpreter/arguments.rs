//! Gives the arguments of a call to the parameters of a Python function.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "register positions and numbers of parameters are far below the limits of usize"
)]

use super::{Code, Interpreter};
use crate::error::Raised;
use crate::heap::{Dict, Function};
use crate::native::Keywords;
use crate::table::Table;
use crate::value::Value;
use crate::vm::Vm;

/// The arguments of a call.
#[derive(Debug, Clone, Copy)]
pub(super) struct Given {
    /// The register of the first positional argument, as a position in the stack.
    pub start: usize,
    /// The number of positional arguments.
    pub count: usize,
    pub keywords: Keywords,
}

impl Code {
    /// The number of parameters that take one argument each.
    fn named(&self) -> usize {
        usize::from(self.positional) + usize::from(self.keyword_only)
    }

    fn parameter(&self, index: usize) -> &str {
        self.locals.get(index).map_or("", String::as_str)
    }
}

impl Interpreter {
    fn copy_register(&mut self, from: usize, to: usize) {
        let value = self.register(from);
        self.set_register(to, value);
    }
}

impl Vm {
    /// Fills the registers of a new frame, which starts at `base`: the parameters, the
    /// cells of the closure, and unset values for the rest.
    ///
    /// The frame can start at the first argument, but only if there are no keywords.
    /// Otherwise it must start after all arguments. No collection happens here.
    pub(super) fn bind_arguments(
        &mut self,
        function: Value,
        code: &Code,
        given: Given,
        base: usize,
    ) -> Result<(), Raised> {
        let Given {
            start,
            count,
            keywords,
        } = given;
        let positional = usize::from(code.positional);
        let named = code.named();
        let taken = count.min(positional);
        // This must come before anything overwrites the arguments.
        let rest = if code.has_rest {
            let (first, end) = (start + taken, start + count);
            let items = self.interpreter.stack.get(first..end).unwrap_or_default();
            self.heap.alloc_tuple(items)?
        } else {
            Value::UNSET
        };
        self.interpreter
            .make_room(base + usize::from(code.registers));
        if base != start {
            for index in 0..taken {
                self.interpreter.copy_register(start + index, base + index);
            }
        }
        let end = base + usize::from(code.registers);
        let others = self.interpreter.stack.get_mut(base + taken..end);
        others.unwrap_or_default().fill(Value::UNSET);
        if code.has_rest {
            self.interpreter.set_register(base + named, rest);
        }
        let mut dict = Value::UNSET;
        if code.has_keywords {
            let table = Table::new();
            dict = self.heap.alloc(Dict { table });
            let position = base + named + usize::from(code.has_rest);
            self.interpreter.set_register(position, dict);
        }
        self.copy_cells(function, code, base)?;
        if !keywords.is_empty(self) {
            self.bind_keywords(function, code, keywords, base, dict)?;
        }
        if count > positional && !code.has_rest {
            return Err(self.too_many_arguments(function, code, count, base));
        }
        if taken < positional {
            self.fill_defaults(function, code, taken, base)?;
        }
        if code.keyword_only > 0 {
            self.fill_keyword_defaults(function, code, base)?;
        }
        Ok(())
    }

    /// Copies the cells of the closure to their registers.
    fn copy_cells(&mut self, function: Value, code: &Code, base: usize) -> Result<(), Raised> {
        let Some(function) = self.heap.get::<Function>(function) else {
            return Err(Raised::unset());
        };
        if function.closure.len() != code.free.len() {
            // Only a damaged file creates a function without its cells.
            return Err(Raised::type_error(format!(
                "{}() needs {} cells, but it has {}",
                code.qualified_name,
                code.free.len(),
                function.closure.len()
            )));
        }
        let first = base + usize::from(code.first_free);
        for (index, &cell) in function.closure.iter().enumerate() {
            self.interpreter.set_register(first + index, cell);
        }
        Ok(())
    }

    fn bind_keywords(
        &mut self,
        function: Value,
        code: &Code,
        keywords: Keywords,
        base: usize,
        dict: Value,
    ) -> Result<(), Raised> {
        let only = usize::from(code.positional_only);
        let by_name = code.locals.get(only..code.named()).unwrap_or_default();
        let mut index = 0;
        while let Some((name, value, next)) = keywords.next(self, index) {
            index = next;
            let Some(text) = self.heap.str(name) else {
                return Err(Raised::type_error("keywords must be strings"));
            };
            let parameter = by_name.iter().position(|known| known == text.as_str());
            let Some(parameter) = parameter else {
                if dict == Value::UNSET {
                    return Err(self.unexpected_keyword(function, code, keywords, name));
                }
                self.add_keyword(dict, name, value)?;
                continue;
            };
            let position = base + only + parameter;
            if self.interpreter.register(position) != Value::UNSET {
                let function = self.function_name(function);
                let name = text.as_str();
                return Err(Raised::type_error(format!(
                    "{function}() got multiple values for argument '{name}'"
                )));
            }
            self.interpreter.set_register(position, value);
        }
        Ok(())
    }

    /// Gives default values to the positional parameters from `taken` on.
    fn fill_defaults(
        &mut self,
        function: Value,
        code: &Code,
        taken: usize,
        base: usize,
    ) -> Result<(), Raised> {
        let positional = usize::from(code.positional);
        let defaults = self.object::<Function>(function)?.defaults;
        let count = self.tuple(defaults).map_or(0, <[Value]>::len);
        for index in taken..positional {
            if self.interpreter.register(base + index) != Value::UNSET {
                continue;
            }
            // The defaults belong to the last parameters. A program can assign more of
            // them than there are parameters.
            let default = (index + count)
                .checked_sub(positional)
                .and_then(|at| self.tuple(defaults)?.get(at).copied());
            let Some(default) = default else {
                let needed = taken..positional.saturating_sub(count);
                return Err(self.missing_arguments(function, code, "positional", needed, base));
            };
            self.interpreter.set_register(base + index, default);
        }
        Ok(())
    }

    fn fill_keyword_defaults(
        &mut self,
        function: Value,
        code: &Code,
        base: usize,
    ) -> Result<(), Raised> {
        let defaults = self.object::<Function>(function)?.keyword_defaults;
        let mut is_missing = false;
        let parameters = usize::from(code.positional)..code.named();
        for index in parameters.clone() {
            if self.interpreter.register(base + index) != Value::UNSET {
                continue;
            }
            let default = self.find_text(defaults, code.parameter(index));
            if let Some(default) = default {
                self.interpreter.set_register(base + index, default);
            } else {
                is_missing = true;
            }
        }
        if is_missing {
            return Err(self.missing_arguments(function, code, "keyword-only", parameters, base));
        }
        Ok(())
    }

    /// Returns the value of a name in a dictionary, or `None` also if there is no
    /// dictionary.
    fn find_text(&self, dict: Value, name: &str) -> Option<Value> {
        let table = &self.heap.get::<Dict>(dict)?.table;
        let mut from = 0;
        // Few functions have more than a handful of these.
        while let Some(index) = table.next_index(from) {
            let (_, key, value) = table.entry(index)?;
            if self.heap.str(key).is_some_and(|key| key.as_str() == name) {
                return Some(value);
            }
            from = index + 1;
        }
        None
    }
}

/// The errors of `CPython` for wrong calls.
impl Vm {
    #[cold]
    #[inline(never)]
    fn missing_arguments(
        &self,
        function: Value,
        code: &Code,
        kind: &str,
        parameters: std::ops::Range<usize>,
        base: usize,
    ) -> Raised {
        let missing: Vec<String> = parameters
            .filter(|&index| self.interpreter.register(base + index) == Value::UNSET)
            .map(|index| format!("'{}'", code.parameter(index)))
            .collect();
        let function = self.function_name(function);
        let count = missing.len();
        let plural = plural(count);
        let names = join_names(&missing);
        Raised::type_error(format!(
            "{function}() missing {count} required {kind} argument{plural}: {names}"
        ))
    }

    #[cold]
    #[inline(never)]
    fn too_many_arguments(
        &self,
        function: Value,
        code: &Code,
        given: usize,
        base: usize,
    ) -> Raised {
        let maximum = usize::from(code.positional);
        let defaults = self.heap.get::<Function>(function).map(|it| it.defaults);
        let defaults = defaults.and_then(|defaults| self.tuple(defaults));
        let defaults = defaults.map_or(0, <[Value]>::len);
        let (expected, is_plural) = if defaults > 0 {
            let minimum = maximum.saturating_sub(defaults);
            (format!("from {minimum} to {maximum}"), true)
        } else {
            (maximum.to_string(), maximum != 1)
        };
        let expected_plural = if is_plural { "s" } else { "" };
        let by_name = (maximum..code.named())
            .filter(|&index| self.interpreter.register(base + index) != Value::UNSET)
            .count();
        let also = if by_name > 0 {
            format!(
                " positional argument{} (and {by_name} keyword-only argument{})",
                plural(given),
                plural(by_name)
            )
        } else {
            String::new()
        };
        let verb = if given == 1 && by_name == 0 {
            "was"
        } else {
            "were"
        };
        let function = self.function_name(function);
        Raised::type_error(format!(
            "{function}() takes {expected} positional argument{expected_plural} \
             but {given}{also} {verb} given"
        ))
    }

    /// The error for a keyword that is no parameter, or one that cannot be given by name.
    #[cold]
    #[inline(never)]
    fn unexpected_keyword(
        &self,
        function: Value,
        code: &Code,
        keywords: Keywords,
        name: Value,
    ) -> Raised {
        let function = self.function_name(function);
        let is_given = |parameter: &&String| {
            let mut index = 0;
            while let Some((name, _, next)) = keywords.next(self, index) {
                index = next;
                let text = self.heap.str(name);
                if text.is_some_and(|text| text.as_str() == parameter.as_str()) {
                    return true;
                }
            }
            false
        };
        let only = code.locals.iter().take(code.positional_only.into());
        let wrong: Vec<&str> = only.filter(is_given).map(String::as_str).collect();
        if !wrong.is_empty() {
            let names = wrong.join(", ");
            return Raised::type_error(format!(
                "{function}() got some positional-only arguments passed as keyword \
                 arguments: '{names}'"
            ));
        }
        let name = self.heap.str(name).map_or("", |name| name.as_str());
        Raised::type_error(format!(
            "{function}() got an unexpected keyword argument '{name}'"
        ))
    }
}

const fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// Writes a list like `'a'`, `'a' and 'b'` or `'a', 'b', and 'c'`.
fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [name] => name.clone(),
        [first, second] => format!("{first} and {second}"),
        [first @ .., last] => format!("{}, and {last}", first.join(", ")),
    }
}
