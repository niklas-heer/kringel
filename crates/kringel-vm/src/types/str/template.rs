//! `str.format`.

use crate::error::{ErrorKind, Raised};
use crate::native::Args;
use crate::types::str::{TextBuilder, characters, copy_text, read};
use crate::value::Value;
use crate::vm::Vm;

/// A specification can contain fields, but those cannot contain more fields.
const MAX_DEPTH: usize = 2;

pub fn format(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let value = args.receiver(vm);
    let text = read(vm, value)?.as_str();
    if !text.is_empty() && !text.contains(['{', '}']) {
        return Ok(value);
    }
    // The values can run any code, so this cannot borrow the text.
    let template = copy_text(vm, text)?;
    let mut values = Values {
        args,
        numbering: Numbering::Unknown,
        next: 0,
        whole: None,
    };
    let mut result = TextBuilder::new();
    expand(vm, &template, &mut values, MAX_DEPTH, &mut result)?;
    values.whole.map_or_else(|| result.finish(vm), Ok)
}

/// Whether the fields have numbers. A template cannot have both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Numbering {
    Unknown,
    Automatic,
    Manual,
}

/// The arguments of `format`.
struct Values {
    args: Args,
    numbering: Numbering,
    /// The position of the next field without a number.
    next: usize,
    /// The result, if it is one whole string of a subclass of `str`.
    whole: Option<Value>,
}

/// `{name!conversion:spec}`
struct Field<'a> {
    name: &'a str,
    conversion: Option<char>,
    spec: &'a str,
}

/// Adds a template with the values in its fields.
fn expand(
    vm: &mut Vm,
    template: &str,
    values: &mut Values,
    depth: usize,
    result: &mut TextBuilder,
) -> Result<(), Raised> {
    let Some(inner_depth) = depth.checked_sub(1) else {
        return Err(Raised::value_error("Max string recursion exceeded"));
    };
    let mut rest = template;
    while let Some(at) = rest.find(['{', '}']) {
        vm.check_stop()?;
        vm.charge_step()?;
        values.whole = None;
        let (text, markup) = rest.split_at_checked(at).unwrap_or((rest, ""));
        result.push(vm, text)?;
        let is_open = markup.starts_with('{');
        let after = markup.get(1..).unwrap_or_default();
        if after.starts_with(if is_open { '{' } else { '}' }) {
            // Two of them stand for one.
            result.push(vm, if is_open { "{" } else { "}" })?;
            rest = after.get(1..).unwrap_or_default();
            continue;
        }
        if !is_open || after.is_empty() {
            let brace = if is_open { '{' } else { '}' };
            return Err(Raised::value_error(format!(
                "Single '{brace}' encountered in format string"
            )));
        }
        let (field, others) = read_field(after)?;
        rest = others;
        let mut value = values.find(vm, field.name)?;
        if let Some(conversion) = field.conversion {
            value = convert(vm, value, conversion)?;
        }
        let is_first = result.as_str().is_empty();
        let shown = if field.spec.contains('{') {
            let mut spec = TextBuilder::new();
            expand(vm, field.spec, values, inner_depth, &mut spec)?;
            result.push_format(vm, value, spec.as_str())?
        } else {
            result.push_format(vm, value, field.spec)?
        };
        values.whole = shown.filter(|_| is_first && rest.is_empty());
    }
    result.push(vm, rest)
}

/// Reads a field after its `{`. Also returns the text after the field.
fn read_field(text: &str) -> Result<(Field<'_>, &str), Raised> {
    let mut chars = text.chars();
    let mut is_in_brackets = false;
    let (name_end, end) = loop {
        let at = text.len().saturating_sub(chars.as_str().len());
        match chars.next() {
            None => return Err(Raised::value_error("expected '}' before end of string")),
            Some(']') => is_in_brackets = false,
            Some(_) if is_in_brackets => {}
            Some('[') => is_in_brackets = true,
            Some('{') => return Err(Raised::value_error("unexpected '{' in field name")),
            Some(end @ ('}' | ':' | '!')) => break (at, end),
            Some(_) => {}
        }
    };
    let mut field = Field {
        name: text.get(..name_end).unwrap_or_default(),
        conversion: None,
        spec: "",
    };
    if end == '}' {
        return Ok((field, chars.as_str()));
    }
    if end == '!' {
        let conversion = chars.next().ok_or_else(|| {
            Raised::value_error("end of string while looking for conversion specifier")
        })?;
        field.conversion = Some(conversion);
        match chars.next() {
            Some('}') => return Ok((field, chars.as_str())),
            None | Some(':') => {}
            Some(_) => {
                return Err(Raised::value_error(
                    "expected ':' after conversion specifier",
                ));
            }
        }
    }
    let spec = chars.as_str();
    let mut depth = 1_usize;
    for (at, character) in spec.char_indices() {
        match character {
            '{' => depth = depth.saturating_add(1),
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 {
            field.spec = spec.get(..at).unwrap_or_default();
            let rest = spec.get(at.saturating_add(1)..);
            return Ok((field, rest.unwrap_or_default()));
        }
    }
    Err(Raised::value_error("unmatched '{' in format spec"))
}

fn convert(vm: &mut Vm, value: Value, conversion: char) -> Result<Value, Raised> {
    match conversion {
        'r' => vm.repr(value),
        's' => vm.str(value),
        'a' => vm.ascii(value),
        _ => {
            let shown = if matches!(conversion, '!'..='~') {
                conversion.to_string()
            } else {
                format!("\\x{:x}", u32::from(conversion))
            };
            Err(Raised::value_error(format!(
                "Unknown conversion specifier {shown}"
            )))
        }
    }
}

impl Values {
    /// The value for a name such as `0.x[key]`.
    fn find(&mut self, vm: &mut Vm, name: &str) -> Result<Value, Raised> {
        let end = name.find(['.', '[']).unwrap_or(name.len());
        let (first, mut rest) = name.split_at_checked(end).unwrap_or((name, ""));
        let mut value = if let Some(position) = self.position(first)? {
            self.args.rest(vm, position).ok_or_else(|| {
                let message =
                    format!("Replacement index {position} out of range for positional args tuple");
                Raised::new(ErrorKind::IndexError, message)
            })?
        } else {
            let key = vm.heap.alloc_str(first)?;
            match self.args.extra_keywords(vm) {
                Some(keywords) => vm.get_item(keywords, key)?,
                None => return Err(Raised::key_error(vm, key)),
            }
        };
        while let Some(kind) = rest.chars().next() {
            vm.charge_step()?;
            let after = rest.get(kind.len_utf8()..).unwrap_or_default();
            let part;
            if kind == '.' {
                let end = after.find(['.', '[']).unwrap_or(after.len());
                (part, rest) = after.split_at_checked(end).unwrap_or((after, ""));
                if !part.is_empty() {
                    value = vm.get_attr_str(value, part)?;
                }
            } else if kind == '[' {
                (part, rest) = after
                    .split_once(']')
                    .ok_or_else(|| Raised::value_error("Missing ']' in format string"))?;
                if let Some(position) = read_number(part)? {
                    let key = vm.try_int(position)?;
                    value = vm.get_item(value, key)?;
                } else if !part.is_empty() {
                    let key = vm.heap.alloc_str(part)?;
                    value = vm.get_item(value, key)?;
                }
            } else {
                return Err(Raised::value_error(
                    "Only '.' or '[' may follow ']' in format field specifier",
                ));
            }
            if part.is_empty() {
                return Err(Raised::value_error("Empty attribute in format string"));
            }
        }
        Ok(value)
    }

    /// The position of a value that has no name. An empty text stands for the next one.
    fn position(&mut self, name: &str) -> Result<Option<usize>, Raised> {
        let number = read_number(name)?;
        let numbering = match number {
            _ if name.is_empty() => Numbering::Automatic,
            Some(_) => Numbering::Manual,
            None => return Ok(None),
        };
        if self.numbering == Numbering::Unknown {
            self.numbering = numbering;
        }
        if self.numbering != numbering {
            return Err(Raised::value_error(if numbering == Numbering::Manual {
                "cannot switch from automatic field numbering to manual field specification"
            } else {
                "cannot switch from manual field specification to automatic field numbering"
            }));
        }
        Ok(Some(number.unwrap_or_else(|| {
            let position = self.next;
            self.next = position.saturating_add(1);
            position
        })))
    }
}

/// Reads a text of digits only. Any other text gives `None`.
fn read_number(text: &str) -> Result<Option<usize>, Raised> {
    let mut number = None;
    for character in text.chars() {
        let Some(digit) = characters::decimal_digit(character) else {
            return Ok(None);
        };
        let next = usize::try_from(digit).ok().and_then(|digit| {
            let tens = number.unwrap_or(0_usize).checked_mul(10)?;
            tens.checked_add(digit)
        });
        let next = next.filter(|&next| isize::try_from(next).is_ok());
        number = Some(
            next.ok_or_else(|| Raised::value_error("Too many decimal digits in format string"))?,
        );
    }
    Ok(number)
}
