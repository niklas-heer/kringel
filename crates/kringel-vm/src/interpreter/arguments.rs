//! Gives the arguments of a call to the parameters of a Python function.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "register positions and numbers of parameters are far below the limits of usize"
)]

use super::{Code, Interpreter};
use crate::error::Raised;
use crate::heap::{Dict, Function, TypeId};
use crate::native::{Keywords, plural};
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
        let mut keywords_bound = false;
        if code.has_keywords {
            if usize::from(code.positional_only) == named
                && !keywords.is_empty(self)
                && let Some(cloned) = self.clone_exact_str_dict(keywords)?
            {
                dict = cloned;
                keywords_bound = true;
            } else {
                let table = Table::new();
                dict = self.heap.alloc(Dict { table });
            }
            let position = base + named + usize::from(code.has_rest);
            self.interpreter.set_register(position, dict);
        }
        if !code.free.is_empty() {
            self.copy_cells(function, code, base)?;
        }
        let (filled_positional, filled_kwonly) = if !keywords_bound && !keywords.is_empty(self) {
            // A keyword can have an `__eq__` and a `__hash__` of its own. The frame is not
            // there yet, so without this they would use the same registers.
            let outer = self.interpreter.reserved_end;
            self.interpreter.reserved_end = outer.max(end);
            let bound = self.bind_keywords(function, code, keywords, base, dict);
            self.interpreter.reserved_end = outer;
            bound?
        } else {
            (0, 0)
        };
        if count > positional && !code.has_rest {
            return Err(self.too_many_arguments(function, code, count, base));
        }
        if taken + filled_positional < positional {
            self.fill_defaults(function, code, taken, base)?;
        }
        if filled_kwonly < usize::from(code.keyword_only) {
            self.fill_keyword_defaults(function, code, base)?;
        }
        Ok(())
    }

    /// If `keywords` is an exact dictionary whose keys are all exact strings, returns a fresh
    /// copy of it so a `**kwargs`-only function avoids re-hashing every key.
    fn clone_exact_str_dict(&self, keywords: Keywords) -> Result<Option<Value>, Raised> {
        let Keywords::Dict(source) = keywords else {
            return Ok(None);
        };
        let Some(source) = self.heap.get_exact::<Dict>(source) else {
            return Ok(None);
        };
        let mut all_exact_str = true;
        source
            .table
            .for_each_live(|key, _| all_exact_str &= self.heap.str_exact(key).is_some());
        if !all_exact_str {
            return Ok(None);
        }
        let table = source
            .table
            .try_compact_clone()
            .map_err(|_| Raised::memory_error())?;
        Ok(Some(self.heap.alloc(Dict { table })))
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
    ) -> Result<(usize, usize), Raised> {
        let positional = usize::from(code.positional);
        let only = usize::from(code.positional_only);
        let by_name = code.locals.get(only..code.named()).unwrap_or_default();
        let mut filled_positional = 0_usize;
        let mut filled_kwonly = 0_usize;
        let mut index = 0_usize;
        if dict == Value::UNSET
            && let Keywords::Dict(source) = keywords
            && let Some(source_dict) = self.heap.get_exact::<Dict>(source)
        {
            while let Some((at, _, name, value)) = source_dict.table.next_entry(index) {
                let Some(text) = self.heap.str_exact(name) else {
                    index = at;
                    break;
                };
                let Some(parameter) = by_name.iter().position(|known| known == text.as_str())
                else {
                    index = at;
                    break;
                };
                let position = base + only + parameter;
                if self.interpreter.register(position) != Value::UNSET {
                    index = at;
                    break;
                }
                self.interpreter.set_register(position, value);
                if only + parameter < positional {
                    filled_positional += 1;
                } else {
                    filled_kwonly += 1;
                }
                index = at + 1;
            }
            if source_dict.table.next_entry(index).is_none() {
                return Ok((filled_positional, filled_kwonly));
            }
        }
        while let Some((name, value, next)) = keywords.next(self, index) {
            index = next;
            let Some(text) = self.heap.str(name) else {
                return Err(Raised::type_error("keywords must be strings"));
            };
            let parameter = if self.type_of(name) == TypeId::STR {
                by_name.iter().position(|known| known == text.as_str())
            } else {
                self.find_equal(by_name, name)?
            };
            let Some(parameter) = parameter else {
                if dict == Value::UNSET {
                    return Err(self.unexpected_keyword(function, code, keywords, name));
                }
                self.add_keyword(dict, name, value)?;
                continue;
            };
            let position = base + only + parameter;
            if self.interpreter.register(position) != Value::UNSET {
                let name = self.keyword_text(name)?;
                let function = self.function_name(function);
                return Err(Raised::type_error(format!(
                    "{function}() got multiple values for argument '{name}'"
                )));
            }
            self.interpreter.set_register(position, value);
            if only + parameter < positional {
                filled_positional += 1;
            } else {
                filled_kwonly += 1;
            }
        }
        Ok((filled_positional, filled_kwonly))
    }

    /// Finds the parameter that a keyword of a subclass of `str` is equal to.
    #[cold]
    #[inline(never)]
    fn find_equal(&mut self, names: &[String], keyword: Value) -> Result<Option<usize>, Raised> {
        for (index, name) in names.iter().enumerate() {
            let name = self.heap.alloc_str(name)?;
            if self.equal(keyword, name)? {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    /// Returns `str(keyword)`, which a subclass can change, for a message.
    fn keyword_text(&mut self, keyword: Value) -> Result<String, Raised> {
        let text = self.str(keyword)?;
        let text = self.heap.str(text);
        Ok(text.map_or_else(String::new, |text| text.as_str().to_owned()))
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
            // A program can assign more default values than there are parameters. `CPython`
            // shows a negative number then.
            let sign = if defaults > maximum { "-" } else { "" };
            let minimum = maximum.abs_diff(defaults);
            (format!("from {sign}{minimum} to {maximum}"), true)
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
        &mut self,
        function: Value,
        code: &Code,
        keywords: Keywords,
        name: Value,
    ) -> Raised {
        let wrong = match self.positional_keywords(code, keywords) {
            Ok(wrong) => wrong,
            Err(raised) => return raised,
        };
        if !wrong.is_empty() {
            let function = self.function_name(function);
            return Raised::type_error(format!(
                "{function}() got some positional-only arguments passed as keyword \
                 arguments: '{}'",
                wrong.join(", ")
            ));
        }
        match self.keyword_text(name) {
            Ok(name) => {
                let function = self.function_name(function);
                Raised::type_error(format!(
                    "{function}() got an unexpected keyword argument '{name}'"
                ))
            }
            Err(raised) => raised,
        }
    }

    /// Returns the keywords that name a parameter that takes only positional arguments.
    fn positional_keywords(
        &mut self,
        code: &Code,
        keywords: Keywords,
    ) -> Result<Vec<String>, Raised> {
        let mut wrong = Vec::new();
        let only = usize::from(code.positional_only);
        for parameter in code.locals.get(..only).unwrap_or_default() {
            let mut index = 0;
            while let Some((name, _, next)) = keywords.next(self, index) {
                index = next;
                let parameter = self.heap.alloc_str(parameter)?;
                if self.equal(name, parameter)? {
                    let text = self.heap.str(name).map_or("", |text| text.as_str());
                    wrong.push(text.to_owned());
                }
            }
        }
        Ok(wrong)
    }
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
